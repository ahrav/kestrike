use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::call::arguments;
use super::{Admitted, swept};
use crate::measure::sha256;
use crate::paths::tests::Scratch;
use crate::tools::measure_host::share::{Doc, Metric, climb};

#[test]
fn a_ceiling_that_the_run_cannot_measure_against_is_refused_ahead_of_a_write() {
    let scratch = Scratch::new("measure-host-ceiling");
    let path = scratch.0.join("ceiling");
    let sizes = sha256::hex(b"sizes");
    let whole = format!(
        "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \"drives\": [{{\"serial\": \"A\", \"write_cache\": \"write through\", \
         \"span_bytes\": 68719476736, \"bytes\": 68719480832}}], \"split\": {{\"workload_sha256\": \"{sizes}\"}}, \
         \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{{\"load\": \"sequential-write\", \
         \"size\": \"workload\", \"bound\": \"drive\", \"held_rung\": 0, \"least_in_flight\": 8, \
         \"ceiling\": {{\"payload_bytes_per_s\": 5}}, \"rungs\": [{{\"road\": \"kernel\", \
         \"depth\": 8, \"queues\": 1, \"load_ahead_s\": 50, \"payload_bytes_per_s\": 5}}]}}]}}"
    );
    let read = |text: &str| {
        std::fs::write(&path, text).expect("the ceiling");
        swept(&path, "A", Metric::Fill, &sizes)
    };
    let own = read(&whole).expect("a ceiling");
    assert_eq!((own.per_s, own.in_flight, own.shape), (5.0, 8, (8, 1)));
    assert_eq!(own.ahead_s, 50);
    for (from, to, reason) in [
        ("\"serial\": \"A\"", "\"serial\": \"B\"", "is not A"),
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

#[test]
fn a_sweep_on_both_roads_gives_the_ceiling_of_the_road_that_it_names() {
    let scratch = Scratch::new("measure-host-roads");
    let path = scratch.0.join("ceiling");
    let sizes = sha256::hex(b"sizes");
    let climb = |road: &str, load: &str, bound: &str, per_s: u64| {
        format!(
            "{{\"road\": \"{road}\", \"load\": \"{load}\", \"size\": \"workload\", \
             \"bound\": \"{bound}\", \"held_rung\": 0, \"least_in_flight\": 8, \
             \"ceiling\": {{\"payload_bytes_per_s\": {per_s}}}, \"rungs\": [{{\"road\": \"{road}\", \
             \"depth\": 8, \"queues\": 1, \"load_ahead_s\": 38, \"payload_bytes_per_s\": {per_s}}}]}}"
        )
    };
    let read = |road: &str, kernel: &str| {
        let ceiling = |load: &str, road: &str, per_s: u64| {
            format!(
                "{{\"load\": \"{load}\", \"size\": \"workload\", \"road\": {road}, \
                 \"ceiling\": {{\"payload_bytes_per_s\": {per_s}}}}}"
            )
        };
        let record = format!(
            "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \"drives\": [{{\"serial\": \"A\", \
             \"write_cache\": \"write through\", \"span_bytes\": 68719476736, \"bytes\": 68719480832}}], \
             \"split\": {{\"workload_sha256\": \"{sizes}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
             \"ceilings\": [{}, {}], \"climbs\": [{}, {}, {}, {}]}}",
            ceiling("random-read", "\"spdk\"", 4),
            ceiling("sequential-write", road, 5),
            climb("kernel", "random-read", "drive", 3),
            climb("spdk", "random-read", "drive", 4),
            climb("kernel", "sequential-write", kernel, 5),
            climb("spdk", "sequential-write", "unsettled", 7),
        );
        fs::write(&path, record).expect("the ceiling");
        swept(&path, "A", Metric::Fill, &sizes).map(|own| (own.per_s, own.ahead_s))
    };
    assert_eq!(read("\"kernel\"", "drive"), Ok((5.0, 38)));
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
            "its sequential-write climb reads unsettled",
        ),
        ("7", "drive", "holds no text at ceilings.1.road"),
    ] {
        let refused = read(road, kernel).expect_err(reason);
        assert!(refused.contains(reason), "{road}, {kernel}: {refused}");
    }
    let hit = swept(&path, "A", Metric::Hit, &sizes)
        .err()
        .expect("SPDK's ceiling");
    let reason = "its road is spdk, and this command drives the kernel's alone";
    assert!(hit.contains(reason), "{hit}");
}

#[test]
fn ceilings_that_do_not_agree_with_one_climb_of_the_load_are_unread() {
    let entry = "{\"load\": \"sequential-write\", \"size\": \"workload\", \"road\": \"kernel\", \
                 \"ceiling\": {\"payload_bytes_per_s\": 5}}";
    let kernel = "{\"road\": \"kernel\", \"load\": \"sequential-write\", \"size\": \"workload\", \
                  \"bound\": \"drive\", \"held_rung\": 0, \"ceiling\": {\"payload_bytes_per_s\": 5}, \
                  \"rungs\": [{\"road\": \"kernel\", \"payload_bytes_per_s\": 5}]}";
    let spdk = "{\"road\": \"spdk\", \"load\": \"sequential-write\", \"size\": \"workload\", \
                \"bound\": \"drive\", \"held_rung\": 0, \"ceiling\": {\"payload_bytes_per_s\": 4}, \
                \"rungs\": [{\"road\": \"spdk\", \"payload_bytes_per_s\": 4}]}";
    let whole = format!("{{\"ceilings\": [{entry}], \"climbs\": [{kernel}, {spdk}]}}");
    let read = |text: &str| {
        let sweep = Doc::read("sweep".to_owned(), text.as_bytes()).expect("one JSON value");
        climb(Metric::Fill, &sweep).map(|own| (own.path, own.payload_per_s))
    };
    let own = read(&whole).map_err(|refusal| refusal.why);
    assert_eq!(own, Ok(("climbs.0".to_owned(), 5.0)));
    let other = entry.replace("sequential-write", "random-read");
    let slower = entry.replace("\"payload_bytes_per_s\": 5", "\"payload_bytes_per_s\": 4");
    for (from, to, reason) in [
        (
            entry,
            other.as_str(),
            "its ceilings hold no entry of sequential-write",
        ),
        (
            "\"ceilings\": [",
            "\"ceilings\": 7, \"rest\": [",
            "where the road of its sequential-write ceiling stands",
        ),
        (
            entry,
            &format!("{entry}, {entry}"),
            "its ceilings hold 2 entries of sequential-write",
        ),
        (
            kernel,
            &format!("{kernel}, {kernel}"),
            "two of its climbs are of one road, of sequential-write",
        ),
        (
            entry,
            slower.as_str(),
            "its ceilings state 4 payload bytes a second for sequential-write",
        ),
        (
            "\"rungs\": [{\"road\": \"kernel\"",
            "\"rungs\": [{\"road\": \"spdk\"",
            "the held rung of its sequential-write climb is of another road",
        ),
    ] {
        let refusal = read(&whole.replacen(from, to, 1)).expect_err(reason);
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
                     \"rungs\": [{{\"road\": \"kernel\", \"depth\": 32, \"queues\": 2, \
                     \"payload_bytes_per_s\": 6825550000, \
                     \"load_ahead_s\": 50}}]}}"
                )
            };
            let ceiling = format!(
                "{{\"form\": 1, \"word\": \"sweep\", \"boot_id\": \"b\", \
                 \"split\": {{\"workload_sha256\": \"{}\"}}, \"condition\": {{\"name\": \"fresh\"}}, \
                 \"drives\": [{{\"serial\": \"{serial}\", \"write_cache\": \"write through\", \
                 \"span_bytes\": 274877906944, \"bytes\": 274877911040}}], \
                 \"climbs\": [{}, {}]}}",
                sha256::hex(text.as_bytes()),
                climb("random-read"),
                climb("sequential-write")
            );
            let wide = ceiling.replace("\"queues\": 2", "\"queues\": 128");
            fs::write(at(&format!("wide-{kind}-{serial}")), wide).expect("a ceiling of 128 queues");
            fs::write(name, ceiling).expect("a ceiling");
        })
    });
    assert_eq!(ceilings.len(), 2);
    fs::write(at("shape"), "{\"read_ops\": 64}").expect("a shape");
    fs::write(at("none"), "{\"read_ops\": 0}").expect("a shape of no request");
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
            line.replace("--kind nvme", "--kind io2"),
            "attaches the kind io2",
        ),
        (
            two.replace("4-5", "4-7").replace(half, fill),
            "fill at saturation takes one drive",
        ),
        (
            line.replace(&format!("{own}/run"), &format!("{own}/open/run")),
            "another user can write",
        ),
        (
            line.replace(&format!("{own}/run"), &format!("{own}/image")),
            "an entry stands at --dir",
        ),
        (line.replace("/shape", "/none"), "the workload of this plan"),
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
        let refused = Admitted::of(&call, &at("top")).err().expect(reason);
        assert!(refused.contains(reason), "{reason}: {refused}");
        assert!(!at("run").exists() && !at("open/run").exists());
    }
}
