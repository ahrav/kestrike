use super::*;

const DRIVE: &str = "/dev/nvme1n1=AWS1";

fn words(line: &str) -> Vec<OsString> {
    line.split(' ').map(OsString::from).collect()
}

fn refused(word: Word, line: &str) -> String {
    read(word, &words(line)).expect_err(line)
}

#[test]
fn a_list_of_processors_names_each_once() {
    assert_eq!(processors("0-2,8"), Some(vec![0, 1, 2, 8]));
    assert_eq!(processors("8,4"), Some(vec![8, 4]));
    for list in [
        "",
        "1,",
        "3-1",
        "1,1",
        "0-2,2",
        "a",
        "-1",
        "1-",
        "4096",
        "0-99999999999",
        "0-4095,0-4095,0",
    ] {
        assert_eq!(processors(list), None, "{list:?}");
    }
}

#[test]
fn a_point_reads_whole_and_states_no_condition_as_found() {
    let line = format!(
        "--drive {DRIVE} --load mixed-95-5 --size 8192 --drive /dev/a=b=2 --depth 16 --queues 2 \
         --rate 900 --cpus 4-7 --limit-s 60 --fio /usr/bin/fio --record out.json"
    );
    let asked = read(Word::Point, &words(&line)).expect("the line reads");
    let drives = [("/dev/nvme1n1", "AWS1"), ("/dev/a=b", "2")];
    assert_eq!(
        asked.drives,
        drives.map(|(path, serial)| (path.to_owned(), serial.to_owned()))
    );
    assert_eq!(asked.condition, Condition::AsFound);
    let point = Point {
        load: Load::Mixed,
        size: Some(8192),
        depth: 16,
        queues: 2,
        rate: Some(900),
        length: None,
        start_at_us: None,
    };
    assert_eq!((asked.point, asked.cpus), (Some(point), vec![4, 5, 6, 7]));
}

#[test]
fn a_line_that_a_word_does_not_take_is_refused_by_its_cause() {
    let rest = "--cpus 1 --limit-s 60 --fio /f --record r";
    let made = format!("--drive {DRIVE} {rest} --condition");
    let read = format!("--drive {DRIVE} {rest} --load random-read");
    let cases = [
        (
            Word::Sweep,
            format!("{made} fresh --depth 4"),
            "sweep takes no --depth",
        ),
        (
            Word::Sweep,
            format!("{made} fresh --load random-read"),
            "sweep takes no --load",
        ),
        (
            Word::Point,
            format!("{read} --size 4096 --depth 1 --queues 1 --rate 0"),
            "--rate 0 is outside 1 to 1000000000",
        ),
        (
            Word::Point,
            format!("{read} --size 4096 --depth 1 --queues 1 --rate 1000000001"),
            "--rate 1000000001 is outside 1 to 1000000000",
        ),
        (
            Word::Sweep,
            format!("{made} fresh --drive /dev/b=2"),
            "sweep takes one --drive",
        ),
        (
            Word::Sweep,
            format!("--drive {DRIVE} {rest}"),
            "--condition is fresh, preconditioned",
        ),
        (
            Word::Condition,
            format!("{made} fresh --workload w"),
            "condition takes no --workload",
        ),
        (
            Word::Point,
            format!("{read} --size 4096 --workload w"),
            "one of --size and --workload",
        ),
        (
            Word::Condition,
            format!("{made} as-found"),
            "--condition is fresh, preconditioned or sustained",
        ),
        (
            Word::Condition,
            format!("{made} --drive"),
            "\"--condition\" takes a value",
        ),
        (
            Word::Condition,
            format!("{made} fresh --depth 4"),
            "condition takes no --depth",
        ),
        (
            Word::Condition,
            format!("{made} fresh --span 4096"),
            "--span is no multiple of 1048576",
        ),
        (
            Word::Condition,
            format!("{made} fresh --condition fresh"),
            "\"--condition\" repeats",
        ),
        (
            Word::Condition,
            format!("{rest} --condition fresh"),
            "takes one --drive or more",
        ),
        (
            Word::Condition,
            format!("--drive /dev/b {rest}"),
            "'=' and a serial, not",
        ),
        (
            Word::Condition,
            format!("--drive /dev/b= {rest}"),
            "'=' and a serial, not",
        ),
        (
            Word::Condition,
            format!("--drive dev/b=1 {rest}"),
            "'=' and a serial, not",
        ),
        (
            Word::Point,
            format!("--drive {DRIVE} {rest} --load discard"),
            "\"discard\" is no load",
        ),
        (
            Word::Point,
            read.clone(),
            "point takes one of --size and --workload",
        ),
        (
            Word::Point,
            format!("{read} --size 100"),
            "--size is no multiple of 4096",
        ),
        (
            Word::Point,
            format!("{read} --size 2097152"),
            "--size 2097152 is outside 1 to 1048576",
        ),
        (
            Word::Point,
            format!("{read} --size 4096 --depth 512"),
            "--depth 512 is outside 1 to 256",
        ),
        (
            Word::Point,
            format!("{read} --size 4096 --depth 0"),
            "--depth 0 is outside 1 to 256",
        ),
        (
            Word::Point,
            format!("{read} --size 4096"),
            "point needs --depth",
        ),
    ];
    for (word, line, cause) in cases {
        let refusal = refused(word, &line);
        assert!(refusal.contains(cause), "{line}: {refusal}");
    }
}

#[test]
fn a_length_and_what_it_leaves_out_stand_together_or_are_refused() {
    let base = "--drive /dev/a=A --cpus 0-3 --limit-s 9 --fio /f --record r --depth 2 --queues 2";
    let point = |rest: &str| {
        let line = format!("{base} {rest}");
        let args: Vec<_> = line.split(' ').map(OsString::from).collect();
        read(Word::Point, &args).map(|asked| asked.point.expect("a point").length)
    };
    let (reads, writes) = ("--load random-read", "--load sequential-write --workload w");
    let seconds = |all, burst| Ok(Some(Length::Seconds { all, burst }));
    assert_eq!(
        point(&format!("{reads} --size 4096 --seconds 30 --burst-s 20")),
        seconds(30, 20)
    );
    assert_eq!(point(&format!("{writes} --seconds 30")), seconds(30, 0));
    let bytes = Ok(Some(Length::Bytes { all: 90, burst: 40 }));
    assert_eq!(
        point(&format!("{writes} --bytes 90 --burst-bytes 40")),
        bytes
    );
    for (rest, reason) in [
        (
            format!("{writes} --seconds 30 --burst-s 30"),
            "outside 1 to 29",
        ),
        (
            format!("{writes} --bytes 90 --burst-bytes 90"),
            "outside 1 to 89",
        ),
        (
            format!("{writes} --bytes 90 --seconds 30"),
            "takes no --seconds",
        ),
        (
            format!("{reads} --workload w --bytes 90"),
            "of sequential writes",
        ),
        (
            format!("{writes} --bytes 90 --burst-s 5"),
            "--burst-s does not stand",
        ),
        (
            format!("{writes} --bytes 90 --rate 5"),
            "--rate does not stand",
        ),
        (
            format!("{writes} --seconds 30 --burst-bytes 5"),
            "--burst-bytes does not stand",
        ),
        (format!("{writes} --burst-s 5"), "--burst-s does not stand"),
        (format!("{writes} --again"), "--again"),
    ] {
        let refused = point(&rest).expect_err(&rest);
        assert!(refused.contains(reason), "{rest}: {refused}");
    }
}

#[test]
fn a_refresh_stands_where_a_flag_is_due_once_and_beside_a_condition_it_can_refresh() {
    let rest = "--drive /d=A --cpus 0 --limit-s 9 --fio /f";
    let line = format!("--condition fresh {rest} --record r");
    let again = |line: &str| read(Word::Condition, &words(line)).map(|asked| asked.again);
    assert_eq!(again(&line), Ok(false));
    for line in [format!("--again {line}"), format!("{line} --again")] {
        assert_eq!(again(&line), Ok(true), "{line}");
    }
    for (line, reason) in [
        (
            format!("--condition fresh {rest} --record --again out"),
            "\"--record\" takes a value",
        ),
        (format!("--again {line} --again"), "--again"),
        (
            format!("--condition sustained {rest} --record r --again"),
            "--again takes fresh or preconditioned",
        ),
    ] {
        let refused = again(&line).expect_err(&line);
        assert!(refused.contains(reason), "{line}: {refused}");
    }
}

const ROAD: &str = "--kind nvme --plugin /p.so --bind /b --wc-manifest /m";

#[test]
fn the_road_through_spdk_reads_its_options_and_sets_the_bound_of_each_wait() {
    let rest = format!("--drive {DRIVE} --cpus 1 --limit-s 60 --fio /f --record r");
    let point = "--load random-read --size 4096 --depth 1 --queues 1";
    let point = |road: &str| read(Word::Point, &words(&format!("{rest} {point} {road}")));
    let kernel = point("--road kernel").expect("the kernel's road");
    assert_eq!(point("--span 1048576").expect("no road").spdk, kernel.spdk);
    assert_eq!(kernel.spdk, None);
    let spdk = point(&format!("--allow-no-iommu --road spdk {ROAD}")).expect("SPDK's road");
    let expected = Spdk {
        alone: true,
        kind: "nvme".to_owned(),
        plugin: "/p.so".to_owned(),
        bind: PathBuf::from("/b"),
        manifest: PathBuf::from("/m"),
        allow_no_iommu: true,
        settle: Duration::from_secs(180),
        grace: Duration::from_secs(60),
        answer: Duration::from_secs(600),
    };
    assert_eq!(spdk.spdk, Some(expected));
    let guarded = point(&format!("--road spdk {ROAD}")).expect("a host with an IOMMU");
    assert!(guarded.spdk.is_some_and(|spdk| !spdk.allow_no_iommu));
    for kind in ["ebs", "hdd"] {
        let road = format!("--road spdk {}", ROAD.replace("nvme", kind));
        let read = point(&road).expect(kind).spdk.expect("one road");
        assert_eq!(read.kind, kind);
    }
}

#[test]
fn a_road_with_an_option_missing_or_misplaced_is_refused_by_its_cause() {
    let rest = format!("--drive {DRIVE} --cpus 1 --limit-s 60 --fio /f --record r");
    let sweep = format!("{rest} --condition fresh");
    let point = format!("{rest} --load random-read --size 4096 --depth 1 --queues 1");
    let without = |flag: &str| {
        let (ahead, behind) = ROAD.split_once(flag).expect("the flag");
        let behind = behind
            .trim_start()
            .split_once(' ')
            .map_or("", |(_, rest)| rest);
        format!("{point} --road spdk {ahead}{behind}")
            .trim_end()
            .to_owned()
    };
    let cases = [
        (
            Word::Point,
            format!("{point} --road user"),
            "takes no --road \"user\"",
        ),
        (
            Word::Point,
            format!("{point} --road both {ROAD}"),
            "point takes no --road \"both\"",
        ),
        (
            Word::Sweep,
            format!("{sweep} --road user {ROAD}"),
            "sweep takes no --road \"user\"",
        ),
        (
            Word::Condition,
            format!("{sweep} --road kernel"),
            "condition takes no --road",
        ),
        (
            Word::Condition,
            format!("{sweep} --allow-no-iommu"),
            "takes no --allow-no-iommu",
        ),
        (
            Word::Point,
            format!("{point} --plugin /p.so"),
            "takes no --plugin on the kernel's",
        ),
        (Word::Point, without("--kind"), "point needs --kind"),
        (Word::Point, without("--plugin"), "point needs --plugin"),
        (Word::Point, without("--bind"), "point needs --bind"),
        (
            Word::Point,
            without("--wc-manifest"),
            "point needs --wc-manifest",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {}", ROAD.replace("nvme", "ssd")),
            "--kind \"ssd\" is none of",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {}", ROAD.replace("/p.so", "p.so")),
            "--plugin \"p.so\" is no absolute path",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {ROAD}").replace("--record", "--record --allow-no-iommu"),
            "\"--record\" takes a value",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {}", ROAD.replace("/b", "b")),
            "--bind \"b\" is no absolute path",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {}", ROAD.replace("/m", "m")),
            "--wc-manifest \"m\" is no absolute path",
        ),
        (
            Word::Point,
            format!("{point} --allow-no-iommu --allow-no-iommu --road spdk {ROAD}"),
            "unknown argument \"--allow-no-iommu\"",
        ),
        (
            Word::Point,
            format!("{point} --seconds 30 --road spdk {ROAD}"),
            "takes no --seconds on the road through SPDK",
        ),
        (
            Word::Point,
            format!("{point} --start-at-us 9 --road spdk {ROAD}"),
            "takes no --start-at-us on the road through SPDK",
        ),
        (
            Word::Point,
            format!("{point} --road spdk {ROAD} --bytes 9"),
            "takes no --bytes on the road through SPDK",
        ),
    ];
    for (word, line, cause) in cases {
        let refusal = refused(word, &line);
        assert!(refusal.contains(cause), "{line}: {refusal}");
    }
}

#[test]
fn a_sweep_takes_one_road_or_both() {
    let rest = format!("--drive {DRIVE} --cpus 1 --limit-s 60 --fio /f --record r");
    for (road, alone) in [("spdk", true), ("both", false)] {
        let line = format!("{rest} --condition fresh --road {road} {ROAD}");
        let asked = read(Word::Sweep, &words(&line)).expect(road);
        assert_eq!(asked.spdk.map(|spdk| spdk.alone), Some(alone));
    }
}

#[test]
fn the_usage_of_each_word_that_binds_a_drive_asks_for_a_platform_reset() {
    let asks = "reboot the host ahead of the next bind, by a platform reset and no kexec.";
    for word in [Word::Sweep, Word::Point] {
        assert_eq!(usage(word).matches(asks).count(), 1, "{word:?}");
    }
}
