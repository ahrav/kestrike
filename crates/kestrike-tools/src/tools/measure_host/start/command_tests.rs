use std::ffi::OsString;

use super::{arguments, share};

fn read(line: &str, environ: &[(&str, &str)]) -> Result<super::Asked, String> {
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    let environ = environ.iter();
    let environ = environ.map(|(name, value)| (name.into(), value.into()));
    arguments(&args, environ.collect())
}

const LIMIT: (&str, &str) = ("KESTRIKE_CELL_LIMIT_S", "90");

#[test]
fn a_call_gives_each_owner_its_drive_and_processors_and_reads_the_words_from_the_run_s_end() {
    let line =
        "--owner /dev/nvme1n1=A@0-3 --owner /dev/nvme2n1=B@4,6 --dir d --load-at-us 7 -- m x --dir";
    let asked = read(line, &[LIMIT, ("KESTRIKE_CELL_ENDS", "saturation")]).expect("a call");
    let owners = asked.owners.iter();
    let owners: Vec<_> = owners
        .map(|owner| {
            (
                owner.device.as_str(),
                owner.serial.as_str(),
                owner.cpus.clone(),
            )
        })
        .collect();
    let first = ("/dev/nvme1n1", "A", vec![0, 1, 2, 3]);
    assert_eq!(owners, [first, ("/dev/nvme2n1", "B", vec![4, 6])]);
    assert_eq!(asked.words, ["load", "steady", "saturation"]);
    assert_eq!(
        (asked.program, asked.args),
        ("m".into(), vec!["x".into(), "--dir".into()])
    );
    assert_eq!((asked.load_at_us, asked.limit_us), (7, 210_000_000));
    let whole = read("--owner /dev/a=A@0-1 --dir d -- m", &[LIMIT]).expect("a call");
    assert_eq!(whole.words.len(), 5);
}

#[test]
fn a_faulty_call_is_refused_by_its_reason() {
    for (line, reason) in [
        ("--owner /dev/a=A@0-1 --dir d", "behind -- is missing"),
        ("--dir d -- m", "--owner is missing"),
        ("--owner /dev/a=A@0 --dir d -- m", "two processors or more"),
        ("--owner /dev/a=A@127-128 --dir d -- m", "below 128"),
        ("--owner a=A@0-1 --dir d -- m", "a node under /dev"),
        (
            "--owner /dev/a=A@0-1 --owner /dev/b=B@1-2 --dir d -- m",
            "A and B share",
        ),
        (
            "--owner /dev/a=A@0-1 --owner /dev/b=A@2-3 --dir d -- m",
            "A and A share",
        ),
        ("--owner /dev/a=A@0-1 -- m", "--dir is missing"),
        (
            "--owner /dev/a=A@0-1 --dir d --load-at-us x -- m",
            "--load-at-us takes",
        ),
    ] {
        let refused = read(line, &[LIMIT]).err().expect(line);
        assert!(refused.contains(reason), "{line}: {refused}");
    }
    let line = "--owner /dev/a=A@0-1 --dir d -- m";
    for (environ, reason) in [
        (vec![], "KESTRIKE_CELL_LIMIT_S takes"),
        (
            vec![LIMIT, ("KESTRIKE_CELL_STEP", "3,4")],
            "KESTRIKE_CELL_STEP is set",
        ),
        (
            vec![LIMIT, ("KESTRIKE_CELL_ENDS", "")],
            "KESTRIKE_CELL_ENDS reads",
        ),
    ] {
        let refused = read(line, &environ).err().expect(reason);
        assert!(refused.contains(reason), "{reason}: {refused}");
    }
}

#[test]
fn owners_share_node_0_s_free_pages_evenly_and_none_starts_without_one() {
    assert_eq!(share("4097\n", 2), Ok(2048));
    assert!(share("1\n", 2).is_err_and(|why| why.contains("1 free")));
    assert!(share("\n", 2).is_err());
}
