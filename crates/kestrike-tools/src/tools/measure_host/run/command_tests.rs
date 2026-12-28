use std::ffi::OsString;

use super::{arguments, swept};
use crate::measure::sha256;
use crate::paths::tests::Scratch;
use crate::tools::measure_host::share::Metric;

const CALL: &str = "--kind nvme --drive /dev/nvme1n1=A@0-1 --ceiling /c --metric hit --load half \
                    --pairs 10 --raw-cpus 4-7 --fio /fio --measure /m \
                    --commit 0123456789abcdef0123456789abcdef01234567 --wc-manifest /w --shape /s \
                    --dir /d";

fn read(line: &str) -> Result<super::Call, String> {
    let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
    arguments(&args)
}

#[test]
fn a_call_reads_and_a_faulty_one_is_refused_by_its_reason() {
    let call = read(CALL).expect("a call");
    assert_eq!((call.pairs, call.burst_s, call.drives.len()), (10, 20, 1));
    for (from, to, reason) in [
        ("--pairs 10", "--pairs 9", "--pairs takes 10"),
        ("--pairs 10", "--pairs 10 --burst-s 4", "--burst-s takes 5"),
        ("--ceiling /c", "", "takes one --ceiling"),
        ("--metric hit", "--metric hits", "--metric takes"),
        ("--load half", "--load full", "--load takes"),
        ("--kind nvme", "--kind ../nvme", "--kind takes"),
        ("--commit 0123", "--commit 012", "--commit takes 40"),
        ("--dir /d", "--dir d", "--dir takes an absolute path"),
        ("@0-1", "@0", "two processors or more"),
        ("--fio /fio", "", "--fio is missing"),
    ] {
        let line = CALL.replace(from, to);
        let refused = read(&line).err().expect(to);
        assert!(refused.contains(reason), "{to}: {refused}");
    }
}

#[test]
fn a_ceiling_that_the_run_cannot_measure_against_is_refused_ahead_of_a_write() {
    let scratch = Scratch::new("measure-host-ceiling");
    let path = scratch.0.join("ceiling");
    let sizes = sha256::hex(b"sizes");
    let whole = format!(
        "{{\"boot_id\": \"b\", \"drives\": [{{\"serial\": \"A\", \"write_cache\": \"write through\", \
         \"span_bytes\": 68719476736, \"bytes\": 68719480832}}], \"split\": {{\"workload_sha256\": \"{sizes}\"}}, \
         \"condition\": {{\"name\": \"fresh\"}}, \"climbs\": [{{\"load\": \"sequential-write\", \
         \"size\": \"workload\", \"bound\": \"drive\", \"held_rung\": 0, \"least_in_flight\": 8, \
         \"ceiling\": {{\"payload_bytes_per_s\": 5}}, \"rungs\": [{{\"road\": \"kernel\", \
         \"depth\": 8, \"queues\": 1}}]}}]}}"
    );
    let read = |text: &str| {
        std::fs::write(&path, text).expect("the ceiling");
        swept(&path, "A", Metric::Fill, &sizes)
    };
    let own = read(&whole).expect("a ceiling");
    assert_eq!((own.per_s, own.in_flight, own.shape), (5.0, 8, (8, 1)));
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
            "sequential-write",
            "random-read",
            "no sequential-write climb",
        ),
    ] {
        let refused = read(&whole.replace(from, to)).err().expect(to);
        assert!(refused.contains(reason), "{to}: {refused}");
    }
}
