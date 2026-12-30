use super::*;

fn kept(name: &str) -> Vec<u8> {
    let targets = "../../verification/measurement/targets";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(targets)
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn a_workload_s_split_is_the_standing_job_file_s_and_its_payload_the_objects_own_bytes() {
    let split = Split::of(&kept("workload-nvme.json")).expect("the workload reads");
    assert_eq!(split.shares, [(8192, 50), (16384, 25), (241_664, 25)]);
    let blocks = [
        ("bssplit", "8192/50:16384/25:241664/25"),
        ("bs_unaligned", "1"),
    ];
    assert_eq!(
        split.blocks,
        blocks.map(|(key, value)| (key, value.to_owned()))
    );
    assert_eq!(split.region(false), 241_664);
    assert_eq!(split.region(true), 29 * 100 * 241_664);
    let drawn = 8192 + 8192 + 16384 + 241_664;
    assert_eq!(split.payload(&[drawn]), 8192 + 8076 + 15743 + 241_011);
    // Objects of 8,192 and 8,076 bytes have equal weights and share the 8 KiB requests.
    assert_eq!(split.payload(&[16_384, 0, 0]), 8192 + 8076);
    assert_eq!(split.payload(&[0, 16_384, 241_664]), 15743 + 241_011);
}

#[test]
fn a_region_of_drawn_sizes_holds_1_024_of_the_largest_where_100_forced_draws_take_fewer() {
    let split = Split {
        sha256: String::new(),
        shares: vec![(4_096, 50), (8_192, 50)],
        blocks: Vec::new(),
        payloads: vec![4_096.0, 8_192.0],
    };
    assert_eq!(split.region(true), 1_024 * 8_192);
    assert_eq!(split.region(false), 8_192);
}

#[test]
fn a_composed_workload_is_refused_by_the_member_the_reader_does_not_know() {
    let refusal = Split::of(&kept("workload-ebs-full.json")).expect_err("a composed workload");
    assert_eq!(refusal, "composition: the key is unknown");
}

fn drawn(sizes: [u64; 2], gib: u64) -> Workload {
    let [small, large] = sizes;
    let text = format!(
        "{{\"kind\": \"nvme\", \"inputs\": [], \"sizes\": {{\"object_bytes\": [{small}, {large}], \
         \"metadata_bytes\": [48, 48], \"weights\": [1, 1], \"large_object_bytes\": {large}, \
         \"volume_gib\": {gib}, \"population_objects\": 1000, \"keys\": \"uniform\"}}, \
         \"rates\": {{\"concurrency\": 1, \"requests_per_second\": 1, \"miss_share\": 0.05, \
         \"raw_flush\": false}}, \"durations\": {{\"steady_s\": 30, \"saturation_s\": 40, \
         \"restart_span_s\": 1, \"refill_cap_s\": 60}}, \"seeds\": [6]}}"
    );
    Workload::read(text.as_bytes()).expect("the workload reads")
}

/// The job file's own rule takes a span that holds 1,024 of the largest size and 100 times the
/// sizes that the span's end can force.
#[test]
fn a_region_of_drawn_sizes_is_the_least_span_that_the_job_file_s_own_rule_takes() {
    const MIB: u64 = 1 << 20;
    for (sizes, gib, refused) in [
        ([MIB / 2, MIB], 1, None),
        (
            [MIB / 2, MIB + 4_096],
            1,
            Some("larger than 1/1024 of the span"),
        ),
        ([53_248, MIB], 2, None),
        ([49_152, MIB], 2, Some("more than 1 in 100")),
    ] {
        let split = Split {
            sha256: String::new(),
            shares: sizes.map(|size| (size, 50)).to_vec(),
            blocks: Vec::new(),
            payloads: Vec::new(),
        };
        let held = fio::fit(&drawn(sizes, gib)).map_err(|refusal| refusal.to_string());
        let region = split.region(true);
        assert_eq!(
            region <= gib << 30,
            held.is_ok(),
            "{sizes:?}: {region}, {held:?}"
        );
        match (held, refused) {
            (Ok(()), None) => {}
            (Err(why), Some(rule)) => assert!(why.contains(rule), "{sizes:?}: {why}"),
            (held, _) => panic!("{sizes:?}: {held:?}"),
        }
    }
}
