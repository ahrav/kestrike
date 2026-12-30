use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::super::call::arguments;
use super::{Admitted, durable, shaped, swept};
use crate::measure::sha256;
use crate::paths::tests::Scratch;
use crate::tools::measure_host::share::{Doc, Metric, climb};

#[test]
fn a_ceiling_that_the_run_cannot_measure_against_is_refused_ahead_of_a_write() {
    let scratch = Scratch::new("measure-host-ceiling");
    let path = scratch.0.join("ceiling");
    let sizes = sha256::hex(b"sizes");
    let whole = format!(
        "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \"drives\": [{{\"serial\": \"A\", \"nsid\": 1, \"write_cache\": \"write through\", \
         \"processor_queues\": [[4, 0]], \
         \"span_bytes\": 68719476736, \"bytes\": 68719480832}}], \"split\": {{\"workload_sha256\": \"{sizes}\"}}, \
         \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{{\"load\": \"sequential-write\", \
         \"size\": \"workload\", \"bound\": \"drive\", \"held_rung\": 0, \"least_in_flight\": 8, \
         \"ceiling\": {{\"payload_bytes_per_s\": 5}}, \"rungs\": [{{\"road\": \"kernel\", \
         \"serial\": \"A\", \"nsid\": 1, \"load\": \"sequential-write\", \"size\": \"workload\", \
         \"depth\": 8, \"queues\": 1, \"load_ahead_s\": 50, \"payload_bytes_per_s\": 5}}]}}]}}"
    );
    let read = |text: &str| {
        std::fs::write(&path, text).expect("the ceiling");
        swept(&path, "A", Metric::Fill, &sizes)
    };
    let own = read(&whole).expect("a ceiling");
    assert_eq!((own.per_s, own.in_flight, own.shape), (5.0, 8, (8, 1)));
    assert_eq!(own.ahead_s, 50);
    assert_eq!(own.queues, [(4, 0)]);
    for (from, to, reason) in [
        ("\"serial\": \"A\"", "\"serial\": \"B\"", "is not A"),
        (
            "\"processor_queues\": [[4, 0]], ",
            "",
            "lacks the member drives.0.processor_queues",
        ),
        ("[[4, 0]]", "[[4]]", "drives.0.processor_queues.0.1"),
        ("\"drive\"", "\"unsettled\"", "reads unsettled"),
        ("kernel", "spdk", "its road is spdk"),
        ("write through", "write back", "reports write back"),
        ("fresh", "sustained", "under the condition sustained"),
        ("68719476736", "68719476737", "no whole count of GiB"),
        (
            "68719480832",
            "68719480831",
            "under 4096 bytes of the drive",
        ),
        (sizes.as_str(), "0", "of another workload"),
        (
            "\"form\": 1",
            "\"form\": 2",
            "no record of measure-raw sweep",
        ),
        (
            "\"word\": \"sweep\"",
            "\"word\": \"point\"",
            "no record of measure-raw sweep",
        ),
        ("\"drives\": [", "\"drives\": [{}, ", "more drives than one"),
        (
            "\"depth\": 8",
            "\"depth\": 257",
            "depth and queues (257, 1)",
        ),
        ("\"queues\": 1", "\"queues\": 0", "depth and queues (8, 0)"),
        (
            "sequential-write",
            "random-read",
            "no sequential-write climb",
        ),
    ] {
        let refused = read(&whole.replace(from, to)).err().expect(to);
        assert!(refused.contains(reason), "{to}: {refused}");
    }
}

const SHAPE: &str = "{\"read_ops\": 64, \"read_commands\": 4, \"read_ahead\": 0, \"buffer_bytes\": 131072, \
                     \"table_depth\": 8, \"metadata_commands\": 1}";

fn cell(file: &str) -> String {
    let cell = "../kestrike/src/storage/device/spdk/hardware_tests/cell";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(cell).join(file);
    fs::read_to_string(path).expect("the cell's source")
}

#[test]
fn a_shape_that_the_cell_s_input_check_refuses_by_its_text_is_refused_ahead_of_a_write() {
    for (file, stated) in [
        (
            "inputs.rs",
            "(a table_depth below 8, or above the 192 commands",
        ),
        ("device.rs", "    ReservationLimits::new(2, 2, 10, 10)"),
        ("owner.rs", "pub(crate) const CHUNK_LEN: u32 = 8192;\n"),
        (
            "../../../../volume/read.rs",
            "\npub const MAX_READ_AHEAD: u8 = 7;\n",
        ),
        (
            "../../limits.rs",
            "\npub(crate) const MAX_COMMAND: u32 = 256 << 10;\n",
        ),
    ] {
        assert_eq!(cell(file).matches(stated).count(), 1, "{file}: {stated}");
    }
    let scratch = Scratch::new("measure-host-shape");
    let path = scratch.0.join("shape");
    let read = |text: &str| {
        fs::write(&path, text).expect("the shape");
        shaped(&path)
    };
    let more = |member: &str| SHAPE.replace('}', &format!(", {member}}}"));
    for text in [
        SHAPE.to_owned(),
        SHAPE.replace("\"table_depth\": 8", "\"table_depth\": 192"),
        more("\"write_join\": 0"),
        more("\"write_join\": 131072"),
        more("\"write_join\": 262144").replace("131072", "524288"),
        more("\"best_fit\": false, \"hold_full\": true"),
        SHAPE.replace("\"read_ahead\": 0", "\"read_ahead\": 7"),
        SHAPE.replace("131072", "8192"),
        SHAPE.replace("131072", "2097152"),
    ] {
        assert_eq!(read(&text), Ok(64), "{text}");
    }
    for (text, reason) in [
        ("{\"read_ops\": 64}".to_owned(), "read_commands"),
        ("[]".to_owned(), "no JSON object"),
        (more("\"depth\": 8"), "depth"),
        (more("\"best_fit\": 1"), "best_fit"),
        (more("\"write_join\": 4294967296"), "write_join"),
        (more("\"write_join\": 4097"), "a write_join of 4097"),
        (more("\"write_join\": 135168"), "a write_join of 135168"),
        (
            more("\"write_join\": 266240").replace("131072", "524288"),
            "a write_join of 266240",
        ),
        (
            SHAPE.replace("\"table_depth\": 8", "\"table_depth\": 7"),
            "a table_depth of 7",
        ),
        (
            SHAPE.replace("\"table_depth\": 8", "\"table_depth\": 193"),
            "a table_depth of 193",
        ),
        (
            SHAPE.replace("\"metadata_commands\": 1", "\"metadata_commands\": 2"),
            "4 read commands, 2 of metadata and 2 of the reservation",
        ),
        (
            SHAPE.replace("\"read_ahead\": 0", "\"read_ahead\": 8"),
            "a read_ahead of 8",
        ),
        (SHAPE.replace("131072", "4096"), "a buffer_bytes of 4096"),
        (SHAPE.replace("131072", "12288"), "a buffer_bytes of 12288"),
        (
            SHAPE.replace("131072", "4194304"),
            "a buffer_bytes of 4194304",
        ),
        (SHAPE.replace("64", "0"), "a count of 0"),
        (
            SHAPE.replace("\"read_commands\": 4", "\"read_commands\": 0"),
            "a count of 0",
        ),
        (SHAPE.replace("131072", "0"), "a count of 0"),
        (
            SHAPE.replace("\"metadata_commands\": 1", "\"metadata_commands\": 0"),
            "a count of 0",
        ),
        (
            format!("{SHAPE}{}", " ".repeat(1 << 20)),
            "longer than 1048576",
        ),
    ] {
        let refused = read(&text).expect_err(reason);
        assert!(refused.starts_with("--shape "), "{refused}");
        assert!(refused.contains(reason), "{reason}: {refused}");
    }
    fs::write(&path, SHAPE).expect("the shape");
    let link = scratch.0.join("link");
    symlink(&path, &link).expect("the link");
    let refused = shaped(&link).expect_err("a link");
    assert!(refused.contains("symbolic link"), "{refused}");
}

#[test]
fn a_directory_that_no_owner_keeps_its_state_in_is_refused_ahead_of_a_write() {
    let local = include_str!("../../../../../kestrike/src/bind/local_fs.rs");
    let (_, local) = local.split_once("LOCAL: [Magic; 7] = [").expect("its list");
    let (local, _) = local.split_once(']').expect("the list's end");
    let known = [
        "TMPFS",
        "EXT4_SUPER",
        "XFS_SUPER",
        "BTRFS_SUPER",
        "F2FS_SUPER",
    ];
    let known = [&known[..], &["BCACHEFS_SUPER", "OVERLAYFS_SUPER"]].concat();
    let known = known.iter().map(|name| format!("libc::{name}_MAGIC"));
    let known: Vec<_> = known.collect();
    let stated: Vec<_> = local.split(',').map(str::trim).collect();
    assert_eq!(stated[..7], known);
    let scratch = Scratch::secluded("measure-host-state");
    let (kept, link) = (scratch.0.join("kept"), scratch.0.join("link"));
    fs::create_dir(&kept).expect("a directory");
    symlink(&kept, &link).expect("a link to it");
    let (none, absent) = (scratch.0.join("none"), scratch.0.join("absent"));
    fs::create_dir(&none).expect("a directory");
    assert_eq!(durable(&kept, &[&none, &absent]), Ok(()));
    let below = kept.join("below");
    fs::create_dir(&below).expect("a directory");
    for path in [&kept, &below] {
        let refused = durable(path, &[&absent, &link]).expect_err("under a root");
        assert!(refused.contains("a reboot discards"), "{refused}");
    }
    let refused = durable(Path::new("/proc"), &[]).expect_err("procfs");
    assert!(refused.contains("file system of type 0x9fa0"), "{refused}");
    let refused = durable(Path::new("/dev/shm"), &[]).expect_err("tmpfs");
    assert!(
        refused.contains("file system of type 0x1021994"),
        "{refused}"
    );
}

#[test]
fn a_sweep_on_both_roads_gives_the_ceiling_of_the_road_that_it_names() {
    let scratch = Scratch::new("measure-host-roads");
    let path = scratch.0.join("ceiling");
    let sizes = sha256::hex(b"sizes");
    let climb = |road: &str, load: &str, bound: &str, per_s: u64| {
        format!(
            "{{\"road\": \"{road}\", \"load\": \"{load}\", \"size\": \"workload\", \
             \"bound\": \"{bound}\", \"ran_out\": \"queues\", \"held_rung\": 0, \"least_in_flight\": 8, \
             \"ceiling\": {{\"payload_bytes_per_s\": {per_s}}}, \"rungs\": [{{\"road\": \"{road}\", \
             \"serial\": \"A\", \"nsid\": 1, \"load\": \"{load}\", \"size\": \"workload\", \
             \"depth\": 8, \"queues\": 1, \"load_ahead_s\": 38, \"payload_bytes_per_s\": {per_s}}}]}}"
        )
    };
    let read = |road: &str, kernel: &str, stands: &str| {
        let ceiling = |load: &str, road: &str, per_s: u64, roads: [(&str, u64); 2]| {
            let [kernel, spdk] = roads.map(|(bound, rate)| {
                format!("\"bound\": \"{bound}\", \"bytes_per_s\": {rate}, \"p99_ns\": 9")
            });
            format!(
                "{{\"load\": \"{load}\", \"size\": \"workload\", \"road\": {road}, \
                 \"ceiling\": {{\"payload_bytes_per_s\": {per_s}}}, \"roads\": \
                 [{{\"road\": \"kernel\", {kernel}}}, {{\"road\": \"spdk\", {spdk}}}]}}"
            )
        };
        let through = if road == "null" { 7 } else { 4 };
        let record = format!(
            "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \"drives\": [{{\"serial\": \"A\", \"nsid\": 1, \
             \"spdk\": {{\"stands\": \"{stands}\"}}, \"write_cache\": \"write through\", \"processor_queues\": [[4, 0]], \
             \"span_bytes\": 68719476736, \"bytes\": 68719480832}}], \
             \"split\": {{\"workload_sha256\": \"{sizes}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
             \"refusal\": \"the drive came back changed\", \
             \"ceilings\": [{}, {}], \"climbs\": [{}, {}, {}, {}]}}",
            ceiling("random-read", "\"spdk\"", 4, [("drive", 3), ("drive", 4)]),
            ceiling(
                "sequential-write",
                road,
                5,
                [(kernel, 5), ("unsettled", through)]
            ),
            climb("kernel", "random-read", "drive", 3),
            climb("spdk", "random-read", "drive", 4),
            climb("kernel", "sequential-write", kernel, 5),
            climb("spdk", "sequential-write", "unsettled", through),
        );
        fs::write(&path, record).expect("the ceiling");
        swept(&path, "A", Metric::Fill, &sizes).map(|own| (own.per_s, own.ahead_s))
    };
    assert_eq!(read("\"kernel\"", "drive", "kernel"), Ok((5.0, 38)));
    for stands in ["bound", "unheld", "unknown"] {
        for metric in [Metric::Fill, Metric::Hit] {
            let refused = read("\"kernel\"", "drive", stands).and_then(|_| {
                swept(&path, "A", metric, &sizes).map(|own| (own.per_s, own.ahead_s))
            });
            let refused = refused.expect_err(stands);
            let reason = format!("since its drive reads {stands} and was not taken back");
            assert!(refused.contains(&reason), "{refused}");
            let own = "; the sweep was refused: the drive came back changed";
            assert!(refused.ends_with(own), "{refused}");
        }
    }
    for (road, kernel, reason) in [
        (
            "null",
            "drive",
            "its roads together give no sequential-write ceiling",
        ),
        (
            "null",
            "unsettled",
            "its sequential-write climb reads unsettled",
        ),
        (
            "\"spdk\"",
            "drive",
            "ceilings.1.road reads spdk, and its roads give kernel",
        ),
        ("7", "drive", "holds no text at ceilings.1.road"),
    ] {
        let refused = read(road, kernel, "kernel").expect_err(reason);
        assert!(refused.contains(reason), "{road}, {kernel}: {refused}");
    }
    let hit = swept(&path, "A", Metric::Hit, &sizes)
        .err()
        .expect("SPDK's ceiling");
    let reason = "its road is spdk, and this command drives the kernel's alone";
    assert!(hit.contains(reason), "{hit}");
}

#[test]
fn a_sweep_record_that_no_sweep_wrote_is_unread_by_the_member_that_tells() {
    let climb_of = |road: &str, per_s: u64, bound: &str| {
        format!(
            "{{\"road\": \"{road}\", \"load\": \"sequential-write\", \"size\": \"workload\", \
             \"bound\": \"{bound}\", \"held_rung\": 0, \"ceiling\": {{\"payload_bytes_per_s\": \
             {per_s}}}, \"rungs\": [{{\"load\": \"sequential-write\", \"size\": \"workload\", \
             \"road\": \"{road}\", \"serial\": \"A\", \"nsid\": 1, \
             \"payload_bytes_per_s\": {per_s}}}]}}"
        )
    };
    let road_of = |road: &str, bound: &str, rate: u64, p99: u64| {
        format!(
            "{{\"road\": \"{road}\", \"bound\": \"{bound}\", \"bytes_per_s\": {rate}, \
             \"p99_ns\": {p99}}}"
        )
    };
    let (kernel, spdk) = (climb_of("kernel", 5, "drive"), climb_of("spdk", 4, "drive"));
    let roads =
        [("kernel", 500), ("spdk", 400)].map(|(road, rate)| road_of(road, "drive", rate, 9));
    let entry = format!(
        "{{\"load\": \"sequential-write\", \"size\": \"workload\", \"road\": \"kernel\", \
         \"ceiling\": {{\"payload_bytes_per_s\": 5}}, \"roads\": [{}, {}]}}",
        roads[0], roads[1]
    );
    let drive =
        "\"drives\": [{\"serial\": \"A\", \"nsid\": 1, \"spdk\": {\"stands\": \"kernel\"}}]";
    let whole = format!("{{{drive}, \"ceilings\": [{entry}], \"climbs\": [{kernel}, {spdk}]}}");
    let read = |text: &str| {
        let sweep = Doc::read("sweep".to_owned(), text.as_bytes()).expect("one JSON value");
        climb(Metric::Fill, &sweep).map(|own| (own.path, own.payload_per_s))
    };
    let taken = |text: &str| read(text).map_err(|refusal| refusal.why);
    let first = Ok(("climbs.0".to_owned(), 5.0));
    assert_eq!(taken(&whole), first);
    let roadless = kernel.replacen("\"road\": \"kernel\", ", "", 1);
    let alone = format!("{{{drive}, \"climbs\": [{roadless}]}}");
    assert_eq!(taken(&alone), first, "one climb and no ceilings");
    let none = whole
        .replace(&format!(", {spdk}"), "")
        .replace(&roads[1], "{\"road\": \"spdk\", \"bound\": \"none\"}");
    assert_eq!(taken(&none), first, "a drive that the binder refused");

    let open = spdk.replace(
        "\"bound\": \"drive\"",
        "\"bound\": \"unsettled\", \"ran_out\": \"queues\"",
    );
    let limited = whole
        .replace(&spdk, &open)
        .replace(&roads[1], &road_of("spdk", "unsettled", 400, 9));
    assert_eq!(taken(&limited), first, "a road at a limit of the drive");
    let paged = limited.replace("\"queues\"", "\"memory\"");
    let other = entry.replace("sequential-write", "random-read");
    let slower = entry.replace("\"payload_bytes_per_s\": 5", "\"payload_bytes_per_s\": 4");
    let named = whole.replace(
        "\"road\": \"kernel\", \"ceiling\"",
        "\"road\": \"spdk\", \"ceiling\"",
    );
    let nulled = whole.replace(
        "\"road\": \"kernel\", \"ceiling\"",
        "\"road\": null, \"ceiling\"",
    );
    let held = |from: &str, to: &str| {
        let (climb, rung) = kernel.split_once("\"rungs\"").expect("its rungs");
        whole.replace(
            &kernel,
            &format!("{climb}\"rungs\"{}", rung.replace(from, to)),
        )
    };
    let tied = [("kernel", 500, 90), ("spdk", 495, 9)];
    let tied = tied.map(|(road, rate, p99)| road_of(road, "drive", rate, p99));
    for (text, reason) in [
        (
            whole.replace(&format!("\"ceilings\": [{entry}], "), ""),
            "lacks the member ceilings",
        ),
        (
            named.replace(&format!(", {spdk}"), ""),
            "ceilings.0.road names spdk, which has no climb",
        ),
        (
            named,
            "ceilings.0.road reads spdk, and its roads give kernel",
        ),
        (
            nulled,
            "ceilings.0.road reads null, and its roads give kernel",
        ),
        (
            paged,
            "ceilings.0.road reads kernel, and its roads give null",
        ),
        (
            whole
                .replace(&roads[0], &tied[0])
                .replace(&roads[1], &tied[1]),
            "ceilings.0.road reads kernel, and its roads give spdk",
        ),
        (
            whole.replace(&roads[1], "{\"road\": \"spdk\", \"bound\": \"none\"}"),
            "ceilings.0.roads.1.bound reads none, and no climb of its road gives that",
        ),
        (
            whole.replace(&spdk, &spdk.replacen("\"road\": \"spdk\", ", "", 1)),
            "lacks the member climbs.1.road",
        ),
        (
            held("\"sequential-write\"", "\"random-read\""),
            "climbs.0.rungs.0.load is not climbs.0.load",
        ),
        (
            held("\"workload\"", "4096"),
            "climbs.0.rungs.0.size is not climbs.0.size",
        ),
        (
            held("\"kernel\"", "\"spdk\""),
            "climbs.0.rungs.0.road is not climbs.0.road",
        ),
        (
            held("\"A\"", "\"B\""),
            "climbs.0.rungs.0.serial is of no drive it names",
        ),
        (
            held("\"nsid\": 1", "\"nsid\": 2"),
            "climbs.0.rungs.0.nsid is of no drive it names",
        ),
        (
            held("\"load\": \"sequential-write\", ", ""),
            "lacks the member climbs.0.rungs.0.load",
        ),
        (
            whole.replace(&entry, &other),
            "its ceilings hold no entry of sequential-write",
        ),
        (
            whole.replace("\"ceilings\": [", "\"ceilings\": 7, \"rest\": ["),
            "where the road of its sequential-write ceiling stands",
        ),
        (
            whole.replace(&entry, &format!("{entry}, {entry}")),
            "its ceilings hold 2 entries of sequential-write",
        ),
        (
            whole.replace(&kernel, &format!("{kernel}, {kernel}")),
            "two of its climbs are of one road, of sequential-write",
        ),
        (
            whole.replace(&entry, &slower),
            "its ceilings state 4 payload bytes a second for sequential-write",
        ),
        (
            whole.replace("\"stands\"", "\"stood\""),
            "lacks the member drives.0.spdk.stands",
        ),
    ] {
        let refusal = read(&text).expect_err(reason);
        assert_eq!(refusal.word, "unread", "{reason}: {}", refusal.why);
        assert!(refusal.why.contains(reason), "{reason}: {}", refusal.why);
    }
}

#[test]
fn a_call_that_no_side_could_follow_is_refused_with_no_directory_made() {
    let scratch = Scratch::secluded("measure-host-admitted");
    let at = |name: &str| scratch.0.join(name);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let targets = at("top/verification/measurement/targets");
    fs::create_dir_all(&targets).expect("the targets");
    let sizes = top.join("verification/measurement/targets/workload-nvme.json");
    let sizes = fs::read_to_string(sizes).expect("the sealed workload");
    let other = sizes.replacen("\"nvme\"", "\"io2\"", 1);
    let texts = [("nvme", &sizes), ("io2", &other)];
    let ceilings = texts.map(|(kind, text)| {
        fs::write(targets.join(format!("workload-{kind}.json")), text).expect("a workload");
        ["A", "B"].map(|serial| {
            let name = at(&format!("ceiling-{kind}-{serial}"));
            let climb = |load: &str| {
                format!(
                    "{{\"load\": \"{load}\", \"size\": \"workload\", \"bound\": \"drive\", \
                     \"held_rung\": 0, \"least_in_flight\": 64, \
                     \"ceiling\": {{\"payload_bytes_per_s\": 6825550000}}, \
                     \"rungs\": [{{\"road\": \"kernel\", \"serial\": \"{serial}\", \
                     \"nsid\": 1, \"load\": \"{load}\", \"size\": \"workload\", \
                     \"depth\": 32, \"queues\": 2, \
                     \"payload_bytes_per_s\": 6825550000, \
                     \"load_ahead_s\": 50}}]}}"
                )
            };
            let ceiling = format!(
                "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \
                 \"split\": {{\"workload_sha256\": \"{}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
                 \"drives\": [{{\"serial\": \"{serial}\", \"nsid\": 1, \"write_cache\": \"write through\", \
                 \"processor_queues\": [[4, 0], [5, 1], [6, 2], [7, 3]], \
                 \"span_bytes\": 274877906944, \"bytes\": 274877911040}}], \
                 \"climbs\": [{}, {}]}}",
                sha256::hex(text.as_bytes()),
                climb("random-read"),
                climb("sequential-write")
            );
            let wide = ceiling.replace("\"queues\": 2", "\"queues\": 128");
            let pairs = (0..128).map(|at| format!("[{at}, {at}]"));
            let pairs = pairs.collect::<Vec<_>>().join(", ");
            let wide = wide.replace("[[4, 0], [5, 1], [6, 2], [7, 3]]", &format!("[{pairs}]"));
            fs::write(at(&format!("wide-{kind}-{serial}")), wide).expect("a ceiling of 128 queues");
            let bound = "\"bound\": \"drive\", ";
            let even = format!("{bound}\"processor_queues\": [[4, 0], [5, 2]], ");
            let even = ceiling.replace(bound, &even);
            fs::write(at(&format!("even-{kind}-{serial}")), even).expect("a climb's own map");
            fs::write(name, ceiling).expect("a ceiling");
        })
    });
    assert_eq!(ceilings.len(), 2);
    fs::write(at("shape"), SHAPE).expect("a shape");
    fs::write(at("none"), "{\"read_ops\": 64}").expect("a shape of one member");
    fs::write(at("image"), "the measure").expect("an image");
    fs::create_dir(at("open")).expect("a directory");
    fs::set_permissions(at("open"), fs::Permissions::from_mode(0o777)).expect("its mode");
    let own = scratch.0.display();
    let line = format!(
        "--kind nvme --drive /dev/nvme0n1=A@0-1 --ceiling {own}/ceiling-nvme-A --metric hit --load half \
         --pairs 10 --raw-cpus 4-5 --fio /fio --measure {own}/image --burst-s 5 \
         --commit 0123456789abcdef0123456789abcdef01234567 --wc-manifest /w --shape {own}/shape \
         --dir {own}/run"
    );
    let second = format!(" --drive /dev/nvme1n1=B@2-3 --ceiling {own}/ceiling-nvme-B --dir");
    let two = line.replace(" --dir", &second);
    let fill = "--metric fill --load saturation";
    let half = "--metric hit --load half";
    for (line, reason) in [
        (
            line.replace("4-5", "4"),
            "a drive 1 processors and its ceiling 2 queues",
        ),
        (two.clone(), "a drive 1 processors and its ceiling 2 queues"),
        (line.replace("4-5", "4-4,4"), "no list of processors"),
        (
            line.replace("4-5", "4,6"),
            "--raw-cpus gives the drive A the processors [4, 6], which its sweep maps to 2 device \
             queues, 0 of them odd, and the ceiling's rung stands on 2 device queues, 1 of them odd",
        ),
        (
            line.replace("/ceiling-", "/even-"),
            "--raw-cpus gives the drive A the processors [4, 5], which its sweep maps to 2 device \
             queues, 1 of them odd, and the ceiling's rung stands on 2 device queues, 0 of them odd",
        ),
        (
            two.replace("4-5", "5,4,7,9")
                .replace(half, fill)
                .replace("--burst-s 5", "--burst-s 90"),
            "the phase that the row reads holds",
        ),
        (
            line.replace("--kind nvme", "--kind io2"),
            "attaches the kind io2",
        ),
        (
            two.replace("4-5", "4-7")
                .replace(half, fill)
                .replace("--burst-s 5", "--burst-s 90"),
            "the phase that the row reads holds",
        ),
        (
            line.replace(&format!("{own}/run"), &format!("{own}/open/run")),
            "another user can write",
        ),
        (
            line.replace(&format!("{own}/run"), &format!("{own}/image")),
            "an entry stands at --dir",
        ),
        (line.replace("/shape", "/none"), "--shape "),
        (
            line.replace(&format!("{own}/run"), "/run/measure-host-admitted"),
            "a reboot discards",
        ),
        (
            line.replace("--burst-s 5", "--burst-s 90")
                .replace(half, fill),
            "the phase that the row reads holds",
        ),
        (
            line.replace("/ceiling-", "/wide-")
                .replace("4-5", "0-127")
                .replace(half, fill),
            "bytes of the burst",
        ),
    ] {
        let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
        let call = arguments(&args).expect("a call");
        let refused = Admitted::of(&call, &at("top"), || Ok(()))
            .err()
            .expect(reason);
        assert!(refused.contains(reason), "{reason}: {refused}");
        assert!(!at("run").exists() && !at("open/run").exists());
    }
}
