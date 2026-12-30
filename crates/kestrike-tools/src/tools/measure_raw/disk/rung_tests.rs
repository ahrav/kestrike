use super::*;

const RECORDED: &str = include_str!("rung_recorded.json");
const TWO_S: Duration = Duration::from_millis(2_100);

fn taken(output: &str, job: &Job) -> Result<Vec<Group>, String> {
    groups(output.as_bytes(), std::slice::from_ref(job), TWO_S)
}

fn job(load: Load) -> Job {
    Job {
        name: "drive-0-4096".to_owned(),
        word: "rung.img".to_owned(),
        load,
        block: Block::One(4096),
        depth: 4,
        queues: 2,
        region: 33_554_432,
        behind: None,
        timed: Some((1, 1)),
        rates: None,
        cpus: vec![20, 21],
    }
}

fn made(job: &Job) -> String {
    output(&[(0, job)])
}

fn output(jobs: &[(u64, &Job)]) -> String {
    let each = jobs.iter();
    let each = each.flat_map(|(at, job)| vec![entry(*at, job); job.queues as usize]);
    let each: Vec<String> = each.collect();
    format!(
        "{{\"fio version\": \"fio-3.32\", \"jobs\": [{}]}}",
        each.join(", ")
    )
}

fn entry(at: u64, job: &Job) -> String {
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
             \"short_ios\": 0, \"drop_ios\": 0, \"lat_ns\": {{\"N\": {count}, \"max\": 90, \
             \"bins\": {{\"700\": {}, \"90\": {count}}}}}}}",
                count * 4096,
                0
            )
        });
    format!(
        "{{\"groupid\": {at}, \"error\": 0, \
         \"job options\": {{{}}}, {}, \"job_runtime\": 1000, \"usr_cpu\": 1.5, \"sys_cpu\": 2.25, \
         \"sync\": {{\"total_ios\": 0}}, \"iodepth_level\": {{{}}}}}",
        stated.join(", "),
        sides.collect::<Vec<_>>().join(", "),
        LEVELS.map(|level| format!("{level:?}: 14.0")).join(", ")
    )
}

#[test]
fn a_recorded_mixed_output_reads_to_fio_s_own_percentiles_and_rates() {
    let read = taken(RECORDED, &job(Load::Mixed)).expect("fio's own output");
    let [group] = &read[..] else {
        panic!("one group: {read:?}");
    };
    // The test uses fio's recorded percentiles as its reference values.
    let figures = |side: &Side| [50, 90, 99].map(|percent| side.percentile_ns(percent));
    let root = reader::parse(RECORDED.as_bytes()).expect("one JSON value");
    let Ok(Value::Array(entries)) = child(&root, "jobs") else {
        panic!("a list of threads");
    };
    let stated = [
        [
            [1_318_912, 1_449_984, 1_597_440],
            [1_613_824, 1_712_128, 1_761_280],
        ],
        [
            [1_318_912, 1_417_216, 1_548_288],
            [1_646_592, 1_728_512, 1_843_200],
        ],
    ];
    let rates = [[11_629_860, 609_085], [11_690_581, 638_337]];
    for ((entry, stated), rates) in entries.iter().zip(stated).zip(rates) {
        let one = thread(0, &job(Load::Mixed), entry).expect("one thread");
        let [read, write, _] = &one.sides;
        assert_eq!(
            [figures(read), figures(write)],
            stated.map(|of| of.map(Some))
        );
        assert_eq!([read.bytes_per_s(), write.bytes_per_s()], rates);
    }
    let [read, write, _] = &group.sides;
    assert_eq!(
        (read.requests, read.bytes, read.ran_ms),
        (5_702, 23_355_392, 1_002)
    );
    assert_eq!(
        (write.requests, write.bytes, write.ran_ms),
        (305, 1_249_280, 1_002)
    );
    assert_eq!(
        (read.requests_per_s(), write.requests_per_s()),
        (5_690, 304)
    );
    assert_eq!(
        (read.bytes_per_s(), write.bytes_per_s()),
        (23_308_774, 1_246_786)
    );
    assert_eq!(figures(read), [1_318_912, 1_433_600, 1_581_056].map(Some));
    assert_eq!(figures(write), [1_646_592, 1_728_512, 1_826_816].map(Some));
    assert_eq!(format!("{:.6}", group.processor_percent), "0.899551");
    assert_eq!(group.depth_levels, [0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(group.shortest_ms, 1_001);
}

#[test]
fn an_output_that_is_not_the_job_s_is_refused_by_name() {
    let mixed = job(Load::Mixed);
    let text = made(&mixed);
    taken(&text, &mixed).expect("the made output reads");
    let write = text.find("\"write\"").expect("a write side");
    let (ahead, behind) = text.split_at(write);
    let writes = |from: &str, to: &str| format!("{ahead}{}", behind.replacen(from, to, 1));
    let whole = |from: &str, to: &str| text.replacen(from, to, 1);
    let cases = [
        (
            whole("fio-3.32", "fio-3.33"),
            "the release is Text(\"fio-3.33\")",
        ),
        (
            whole("\"jobs\"", "\"global options\": {}, \"jobs\""),
            "fio states global options",
        ),
        (
            whole("\"error\": 0", "\"error\": 5"),
            "it ended with error 5",
        ),
        (
            whole("\"groupid\": 0", "\"groupid\": 1"),
            "error 0 in group 1",
        ),
        (
            whole("\"iodepth\": \"4\"", "\"iodepth\": \"8\""),
            "states the option",
        ),
        (whole("\"rwmixread\": \"95\", ", ""), "states the option"),
        (
            whole("\"runtime\": \"1\"", "\"runtime\": \"1\", \"sync\": \"1\""),
            "the option",
        ),
        (
            writes("\"N\": 1000", "\"N\": 0"),
            "its write side completed no request",
        ),
        (
            writes("\"total_ios\": 1000", "\"total_ios\": 0"),
            "differ by 1000, above its 4 in flight",
        ),
        (
            writes("\"short_ios\": 0", "\"short_ios\": 1"),
            "a short or a dropped request",
        ),
        (
            writes("\"drop_ios\": 0", "\"drop_ios\": 1"),
            "a short or a dropped request",
        ),
        (
            text.replace("\"short_ios\": 0", "\"short_ios\": 1"),
            "holds a short or a dropped request",
        ),
        (
            whole("\"bins\": {\"700\": 0, ", "\"bins\": {\"700\": 1, "),
            "holds 1001 of 1000 requests in its bins",
        ),
        (
            writes("\"runtime\": 1000", "\"runtime\": 998"),
            "ran 998 ms of the 1 s asked",
        ),
        (
            writes("\"io_bytes\": 4096000", "\"io_bytes\": 4059136"),
            "differ by 9, above its 4 in flight",
        ),
        (
            writes("\"io_bytes\": 4096000", "\"io_bytes\": 4096001"),
            "moved 4096001 bytes",
        ),
        (
            writes("\"90\": 1000", "\"90\": 999"),
            "holds 999 of 1000 requests in its bins",
        ),
        (
            writes("\"700\": 0", "\"090\": 1000"),
            "holds a bin that is no count",
        ),
        (
            whole("\"usr_cpu\": 1.5", "\"usr_cpu\": 103.0"),
            "it took 105.25 percent",
        ),
        (
            whole("\"usr_cpu\": 1.5", "\"usr_cpu\": 1e999"),
            "\"usr_cpu\" reads 1e999",
        ),
        (
            whole("\"1\": 14.0", "\"1\": -0.5"),
            "\"1\" reads -0.5, which is no share",
        ),
        (whole("\"2\": 14.0, ", ""), "its depth levels are not"),
        (
            whole("\"sync\": {\"total_ios\": 0", "\"sync\": {\"total_ios\": 1"),
            "it synced",
        ),
        (
            writes("\"io_bytes\": 4096000", "\"io_bytes\": 0"),
            "its write side completed no request",
        ),
        (
            text.replace("\"io_bytes\": 4096000", "\"io_bytes\": 4075520"),
            "differ by 10, above its 4 in flight",
        ),
        (format!("{text} trailing"), "bytes behind the value"),
        (format!("another notice\n{text}"), "the output: "),
        (
            whole("\"trim\": {\"total_ios\": 0", "\"trim\": {\"total_ios\": 3"),
            "its trim",
        ),
        (
            text.replace("\"lat_ns\": {\"N\": 0", "\"lat_ns\": {\"N\": 3"),
            "its trim side served",
        ),
    ];
    let (first, later) = text.split_at(text.rfind("{\"groupid\"").expect("a second queue"));
    let later = later.replacen("\"error\": 0", "\"error\": 5", 1);
    let later = (format!("{first}{later}"), "queue 1: it ended with error 5");
    for (output, cause) in cases.into_iter().chain([later]) {
        assert_ne!(output, text, "{cause}: the case changes the output");
        let refusal = taken(&output, &mixed).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
    }
    let two =
        groups(text.as_bytes(), &[mixed.clone(), mixed], TWO_S).expect_err("one entry for two");
    assert_eq!(two, "the output holds no list of 4 threads");
}

#[test]
fn counts_at_issue_and_at_completion_differ_by_the_requests_in_flight_at_most() {
    let read = job(Load::Read);
    let issued = |job: &Job, count: u64| {
        let text = made(job).replace("\"total_ios\": 1000", &format!("\"total_ios\": {count}"));
        taken(&text, job).map(drop)
    };
    assert_eq!(issued(&read, 1000 - 4), Ok(()));
    let mixed = issued(&job(Load::Mixed), 1000 - 3).expect_err("three more on each side");
    assert!(mixed.contains("differ by 6, above its 4"), "{mixed}");
    let refusal = issued(&read, 1000 - 5).expect_err("one more than a queue of depth 4 holds");
    assert!(
        refusal.contains("differ by 5, above its 4 in flight"),
        "{refusal}"
    );
    let late = |count: u64| {
        let text = made(&job(Load::Mixed));
        let write = text.find("\"write\"").expect("a write side");
        let (ahead, behind) = text.split_at(write);
        let bytes = format!("\"total_ios\": 0, \"io_bytes\": {}", 4096 * count);
        let behind = behind
            .replacen("\"total_ios\": 1000, \"io_bytes\": 4096000", &bytes, 1)
            .replacen("\"N\": 1000", &format!("\"N\": {count}"), 1)
            .replacen("\"90\": 1000", &format!("\"90\": {count}"), 1);
        taken(&format!("{ahead}{behind}"), &job(Load::Mixed)).map(drop)
    };
    assert_eq!(late(4), Ok(()), "each write was issued in the warm-up");
    let refusal = late(5).expect_err("more than were in flight");
    assert!(refusal.contains("differ by 5, above its 4"), "{refusal}");
}

#[test]
fn a_pass_moves_each_whole_block_of_its_region() {
    let pass = Job {
        timed: None,
        region: 4096 * 1000 + 3072,
        ..job(Load::Write)
    };
    let text = made(&pass);
    taken(&text, &pass).expect("a whole pass");
    let fewer = text
        .replace("\"N\": 1000", "\"N\": 999")
        .replace("\"90\": 1000", "\"90\": 999");
    let refusal = taken(&fewer, &pass).expect_err("a request short of its bytes");
    assert!(
        refusal.contains("moved 4096000 bytes in 999 requests"),
        "{refusal}"
    );
    let issued = text.replace("\"total_ios\": 1000", "\"total_ios\": 999");
    let refusal = taken(&issued, &pass).expect_err("a pass has no warm-up");
    assert!(refusal.contains("differ by 1, above its 0"), "{refusal}");
    let short = text.replace("\"io_bytes\": 4096000", "\"io_bytes\": 4091904");
    let refusal = taken(&short, &pass).expect_err("a pass short of a block");
    assert!(refusal.contains("and not its whole region"), "{refusal}");
    let six_hours = |output: &str| {
        let output = output.replace("\"runtime\": 1000,", "\"runtime\": 21600216,");
        let elapsed = Duration::from_secs(21_600);
        groups(output.as_bytes(), std::slice::from_ref(&pass), elapsed).map(drop)
    };
    assert_eq!(
        six_hours(&text),
        Ok(()),
        "fio's clock read 216 ms more than the command's 21,600,000"
    );
    let refusal = six_hours(&short).expect_err("a pass of six hours short of a block");
    assert!(refusal.contains("and not its whole region"), "{refusal}");
    let within = |elapsed_ms| {
        let elapsed = Duration::from_millis(elapsed_ms);
        groups(text.as_bytes(), std::slice::from_ref(&pass), elapsed).map(drop)
    };
    assert_eq!(within(985), Ok(()), "1,000 ms are 985 and a 64th of them");
    let refusal = within(984).expect_err("a pass longer than its command saw");
    assert_eq!(
        refusal,
        "fio states a run of 1000 ms, and the command saw 984, which the two clocks' drift of a \
         64th does not span"
    );
}

#[test]
fn threads_that_need_not_have_run_half_the_span_together_are_refused() {
    let within = |job: &Job, elapsed_ms| {
        let output = made(job);
        let elapsed = Duration::from_millis(elapsed_ms);
        groups(output.as_bytes(), std::slice::from_ref(job), elapsed).map(drop)
    };
    assert_eq!(
        within(&job(Load::Read), 2_500),
        Ok(()),
        "2 x 1,000 ms less the 1,500 ms behind the 1 s of warm-up are 500 ms, half of the 1 s"
    );
    let refusal = within(&job(Load::Read), 999).expect_err("a run longer than its command");
    assert_eq!(
        refusal,
        "fio states a run of 1000 ms, and the command saw 999"
    );
    let uneven = made(&job(Load::Read)).replacen("\"runtime\": 1000,", "\"runtime\": 1500,", 1);
    let read = |elapsed_ms| {
        let elapsed = Duration::from_millis(elapsed_ms);
        groups(uneven.as_bytes(), &[job(Load::Read)], elapsed).map(drop)
    };
    assert_eq!(read(2_500), Ok(()));
    let refusal = read(2_501).expect_err("the shorter queue decides");
    assert!(refusal.contains("need not have run half"), "{refusal}");
    let refusal = within(&job(Load::Read), 2_501)
        .expect_err("2 x 1,000 ms less 1,501 ms are 499 ms, under half of the 1 s");
    assert!(
        refusal.contains("need not have run half of the 1 s together"),
        "{refusal}"
    );
    let one = Job {
        queues: 1,
        ..job(Load::Read)
    };
    let two = output(&[(0, &one), (1, &one)]);
    let two = |elapsed_ms| {
        let elapsed = Duration::from_millis(elapsed_ms);
        groups(two.as_bytes(), &[one.clone(), one.clone()], elapsed).map(drop)
    };
    assert_eq!(two(2_500), Ok(()));
    let refusal = two(2_501).expect_err("two drives apart");
    assert!(refusal.contains("need not have run half"), "{refusal}");
}

#[test]
fn the_edges_that_fio_s_clock_and_its_last_bin_set_are_read_as_they_are() {
    let read = job(Load::Read);
    let text = made(&read);
    let short = |ms: u64| text.replacen("\"runtime\": 1000,", &format!("\"runtime\": {ms},"), 1);
    taken(&short(999), &read).expect("fio rounds a run down");
    let refusal = taken(&short(998), &read).expect_err("a run that ended early");
    assert!(
        refusal.contains("queue 0: its read side ran 998 ms"),
        "{refusal}"
    );
    let one = Job {
        queues: 1,
        ..job(Load::Read)
    };
    let slow = made(&one)
        .replace(
            "\"700\": 0, \"90\": 1000",
            "\"90\": 980, \"17112760320\": 20",
        )
        .replace("\"max\": 90", "\"max\": 17112760320");
    let within = |elapsed_s| {
        let elapsed = Duration::from_secs(elapsed_s);
        groups(slow.as_bytes(), std::slice::from_ref(&one), elapsed)
    };
    let refusal = within(16).expect_err("a latency longer than its run");
    assert!(refusal.contains("a latency of 17112760320 ns"), "{refusal}");
    let group = &within(17).expect("a slow drive")[0];
    let figures = [50, 90, 99].map(|percent| group.sides[0].percentile_ns(percent));
    assert_eq!(figures, [Some(90), Some(90), None]);
    let beyond = slow.replace("\"max\": 17112760320", "\"max\": 40000000000");
    let seventeen = Duration::from_secs(17);
    let refusal = groups(beyond.as_bytes(), std::slice::from_ref(&one), seventeen)
        .expect_err("the last bin holds a latency of 40 s under its label of 17.1 s");
    assert!(refusal.contains("a latency of 40000000000 ns"), "{refusal}");
}

#[test]
fn a_drawn_side_moves_no_more_and_no_less_than_its_sizes_allow() {
    let drawn = Job {
        block: Block::Drawn {
            options: vec![("bssplit", "4096/50:16384/50".to_owned())],
            sizes: (4_096, 16_384),
        },
        ..job(Load::Read)
    };
    let of = |bytes: u64| {
        let text = made(&drawn).replace("\"io_bytes\": 4096000", &format!("\"io_bytes\": {bytes}"));
        taken(&text, &drawn).map(drop)
    };
    assert_eq!(of(996 * 4_096), Ok(()));
    assert_eq!(of(1_004 * 16_384), Ok(()));
    for bytes in [
        996 * 4_096 - 1,
        1_004 * 16_384 + 1,
        995 * 4_096,
        1_005 * 16_384,
        996 * 4_096 + 2_048,
    ] {
        let refusal = of(bytes).expect_err("no such draw");
        assert!(refusal.contains("requests of 4096 to 16384"), "{refusal}");
    }
}

const SPDK_RECORDED: &str = include_str!("rung_spdk_recorded.json");

#[test]
fn counts_of_two_threads_whose_sum_passes_64_bits_are_refused() {
    let read = job(Load::Read);
    let each = 1_u64 << 51;
    let text = made(&read)
        .replace("\"total_ios\": 1000", &format!("\"total_ios\": {each}"))
        .replace("\"io_bytes\": 4096000", "\"io_bytes\": 9223372036854775808")
        .replace("\"N\": 1000", &format!("\"N\": {each}"))
        .replace("\"90\": 1000", &format!("\"90\": {each}"));
    let refusal = taken(&text, &read).expect_err("a sum above 64 bits");
    let expected = "drive-0-4096: fio states the counts 9223372036854775808 and \
                    9223372036854775808, whose sum passes 64 bits";
    assert_eq!(refusal, expected);
}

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
    let ran = Duration::from_secs(13);
    let engine = Engine::Spdk { memory_mib: 1024 };
    let read = groups_on(engine, SPDK_RECORDED.as_bytes(), jobs, ran).expect("fio's own output");
    assert_eq!(read[0].queue_ids, [1, 2]);
    let figures = [50, 90, 99].map(|percent| read[0].sides[0].percentile_ns(percent));
    assert_eq!(figures, [102_912, 138_240, 191_488].map(Some));
    assert_eq!(read[0].sides[0].requests_per_s(), 584_990);
    let refused = |engine, output: &str| {
        groups_on(engine, output.as_bytes(), jobs, ran).expect_err("another run's output")
    };
    let one = SPDK_RECORDED.split_once('\n').expect("a line").1;
    assert_eq!(
        refused(engine, one),
        "read: the engine names the queues [2] for its 2, and each thread takes one"
    );
    let other = Engine::Spdk { memory_mib: 1025 };
    assert!(refused(other, SPDK_RECORDED).contains("\"mem_size_mb\""));
    assert!(refused(Engine::Libaio, SPDK_RECORDED).starts_with("the output: "));
    for (id, rule) in [
        (0, "and queue 0 takes no reads or writes"),
        (1, "and queue 1 of the drive has a thread"),
    ] {
        let other = SPDK_RECORDED.replacen(" qid 2\n", &format!(" qid {id}\n"), 1);
        let expected = format!("read: the engine names the queues [1, {id}] for its 2, {rule}");
        assert_eq!(refused(engine, &other), expected);
    }
    let last = SPDK_RECORDED.replacen(" qid 2\n", " qid 65535\n", 1);
    let last = groups_on(engine, last.as_bytes(), jobs, ran).expect("the last ID of a queue");
    assert_eq!(last[0].queue_ids, [1, 65_535]);
    let above = SPDK_RECORDED.replacen(" qid 2\n", " qid 65536\n", 1);
    assert!(refused(engine, &above).starts_with("the output: "));
    let elsewhere = SPDK_RECORDED.replace("00.0 ns=1 qid ", "00.1 ns=1 qid ");
    assert_ne!(elsewhere, SPDK_RECORDED);
    assert!(refused(engine, &elsewhere).starts_with("the output: "));
    let noted = |text: &str| format!("fio: a notice\n{text}");
    assert!(refused(engine, &noted(SPDK_RECORDED)).starts_with("the output: "));
    let kernel = groups(noted(RECORDED).as_bytes(), &[job(Load::Mixed)], ran);
    assert!(kernel.expect_err("a notice").starts_with("the output: "));
}

#[test]
fn a_drawn_pass_ends_within_one_of_its_largest_requests_of_its_region() {
    for (most, region, short, whole) in [
        (4_u64 << 20, 64_u64 << 20, (4 << 20) - 4_096, true),
        (4 << 20, 64 << 20, 4 << 20, false),
        (16_384, 8 << 20, 12_288, true),
        (16_384, 8 << 20, 16_384, false),
    ] {
        let pass = Job {
            timed: None,
            region,
            block: Block::Drawn {
                options: vec![("bssplit", format!("4096/50:{most}/50"))],
                sizes: (4_096, most),
            },
            ..job(Load::Write)
        };
        let moved = |bytes: u64| {
            let text =
                made(&pass).replace("\"io_bytes\": 4096000", &format!("\"io_bytes\": {bytes}"));
            taken(&text, &pass).map(drop)
        };
        let ended = moved(region - short);
        assert_eq!(ended.is_ok(), whole, "{short} of {most}: {ended:?}");
        if let Err(refusal) = ended {
            assert!(refusal.contains("and not its whole region"), "{refusal}");
        }
        let refusal = moved(region + 4_096).expect_err("past its region");
        assert!(refusal.contains("and not its whole region"), "{refusal}");
    }
}

#[test]
fn a_paced_side_completes_no_more_than_its_rate_gives_from_fio_s_start() {
    let paced = |rate: u64| Job {
        rates: Some([rate, 0, 0]),
        ..job(Load::Read)
    };
    let read = |job: &Job| taken(&made(job), job).map(drop);
    assert_eq!(read(&paced(498)), Ok(()));
    let refusal = read(&paced(497)).expect_err("a rate that fio did not hold");
    assert!(
        refusal.contains("completed 1000 requests, above the 998"),
        "{refusal}"
    );
}

#[test]
fn each_paced_side_is_held_to_its_own_rate_by_the_requests_that_completed() {
    let paced = |rates: [u64; 3]| Job {
        rates: Some(rates),
        ..job(Load::Mixed)
    };
    let read = |job: &Job, issued: u64| {
        let text = made(job).replace("\"total_ios\": 1000", &format!("\"total_ios\": {issued}"));
        taken(&text, job).map(drop)
    };
    assert_eq!(read(&paced([498, 498, 0]), 1000), Ok(()));
    let refusal = read(&paced([498, 497, 0]), 998).expect_err("writes above their own rate");
    assert!(
        refusal.contains("its write side completed 1000 requests, above the 998"),
        "497 a second for 2 s and 4 in flight: {refusal}"
    );
    let refusal = read(&paced([497, 498, 0]), 998).expect_err("reads above their own rate");
    assert!(
        refusal.contains("its read side completed 1000 requests, above the 998"),
        "{refusal}"
    );
}

#[test]
fn a_rung_s_rates_rest_on_the_time_of_its_longest_queue() {
    let sized = |block: u64| Job {
        name: format!("drive-0-{block}"),
        block: Block::One(block),
        queues: 1,
        timed: Some((1, 10)),
        ..job(Load::Read)
    };
    let (small, large) = (sized(4_096), sized(12_288));
    let text = output(&[(0, &small), (1, &large)]);
    let (first, second) = text.split_at(text.rfind("{\"groupid\"").expect("a second size"));
    let first = first
        .replace(
            "\"total_ios\": 1000, \"io_bytes\": 4096000, \"runtime\": 1000",
            "\"total_ios\": 3000, \"io_bytes\": 12288000, \"runtime\": 10000",
        )
        .replace("\"N\": 1000", "\"N\": 3000")
        .replace("\"90\": 1000", "\"90\": 3000");
    let second = second.replace(
        "\"io_bytes\": 4096000, \"runtime\": 1000",
        "\"io_bytes\": 12288000, \"runtime\": 12000",
    );
    let output = format!("{first}{second}");
    let elapsed = Duration::from_secs(13);
    let read = groups(output.as_bytes(), &[small, large], elapsed).expect("two sizes");
    let ([requests, bytes], each) = moved(&read).expect("sums within 64 bits");
    assert_eq!(
        bytes, 2_048_000,
        "24,576,000 bytes in the 12 s of the longer size"
    );
    assert_eq!(
        each,
        [1_024_000, 1_024_000],
        "12,288,000 bytes each in those 12 s"
    );
    assert_eq!(requests, 333, "4,000 requests in 12 s");
}

#[test]
fn a_group_s_time_is_that_of_its_longest_queue_wherever_that_queue_stands() {
    let read = job(Load::Read);
    let text = made(&read);
    let (first, second) = text.split_at(text.rfind("{\"groupid\"").expect("a second queue"));
    let second = second.replacen("\"runtime\": 1000,", "\"runtime\": 1500,", 1);
    let group = &taken(&format!("{first}{second}"), &read).expect("two unlike queues")[0];
    let side = &group.sides[0];
    assert_eq!(
        (side.requests, side.bytes, side.ran_ms),
        (2_000, 8_192_000, 1_500)
    );
    assert_eq!(
        (side.requests_per_s(), side.bytes_per_s()),
        (1_333, 5_461_333),
        "2,000 requests and 8,192,000 bytes in 1.5 s"
    );
    assert_eq!(group.shortest_ms, 1_000);
}

#[test]
fn a_group_s_depth_levels_weigh_each_queue_by_the_requests_it_issued() {
    let read = job(Load::Read);
    let text = made(&read);
    let (first, second) = text.split_at(text.rfind("{\"groupid\"").expect("a second queue"));
    let first = first
        .replace("\"1\": 14.0", "\"1\": 60.0")
        .replace("\"2\": 14.0", "\"2\": 40.0");
    let second = second
        .replace(
            "\"total_ios\": 1000, \"io_bytes\": 4096000",
            "\"total_ios\": 3000, \"io_bytes\": 12288000",
        )
        .replace("\"N\": 1000", "\"N\": 3000")
        .replace("\"90\": 1000", "\"90\": 3000")
        .replace("\"1\": 14.0", "\"1\": 20.0")
        .replace("\"2\": 14.0", "\"2\": 80.0");
    let group = &taken(&format!("{first}{second}"), &read).expect("two unlike queues")[0];
    assert_eq!(group.sides[0].requests, 1000 + 3000);
    assert_eq!(
        group.depth_levels[..2],
        [30.0, 70.0],
        "(60 x 1000 + 20 x 3000) / 4000 and (40 x 1000 + 80 x 3000) / 4000"
    );
}
