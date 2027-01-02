use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use super::arguments;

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
    let least = read(&CALL.replace("--pairs 10", "--pairs 2")).expect("two pairs, the least");
    assert_eq!(least.pairs, 2);
    for (from, to, reason) in [
        ("--pairs 10", "--pairs 1", "--pairs takes 2"),
        ("--pairs 10", "--pairs 10 --burst-s 4", "--burst-s takes 5"),
        ("--ceiling /c", "", "takes one --ceiling"),
        ("--metric hit", "--metric hits", "--metric takes"),
        ("--load half", "--load full", "--load takes"),
        ("--kind nvme", "--kind ../nvme", "--kind takes"),
        ("--commit 0123", "--commit 012", "--commit takes 40"),
        ("--dir /d", "--dir d", "--dir takes an absolute"),
        ("--dir /d", "--dir /a/../d", "--dir takes an absolute"),
        ("@0-1", "@0", "two processors or more"),
        ("=A@", "=A=B@", "1 to 20 printable ASCII"),
        ("--fio /fio", "", "--fio is missing"),
    ] {
        let line = CALL.replace(from, to);
        let refused = read(&line).err().expect(to);
        assert!(refused.contains(reason), "{to}: {refused}");
    }
    let mut args: Vec<OsString> = CALL.split_whitespace().map(OsString::from).collect();
    args.extend(["--burst-s".into(), OsString::from_vec(b"3\xff".to_vec())]);
    let refused = arguments(&args).err().expect("a value that is no text");
    assert!(refused.contains("--burst-s"), "{refused}");
}
