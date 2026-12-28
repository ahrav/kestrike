use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use super::super::owners::{Ended, OWN, Ran};
use super::{arguments, free, host_clock, prepared, record, run, share, written};
use crate::hardware_host::{BOOT_ID, boot_id};
use crate::paths::tests::Scratch;

fn read(line: &str, environ: &[(&str, &str)]) -> Result<super::Asked, String> {
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    let environ = environ.iter();
    let environ = environ.map(|(name, value)| (name.into(), value.into()));
    arguments(&args, environ.collect())
}

const LIMIT: (&str, &str) = ("KESTRIKE_CELL_LIMIT_S", "90");

#[test]
fn a_call_gives_each_owner_its_drive_and_processors_and_reads_the_words_from_the_run_s_end() {
    let line = "--owner /dev/nvme1n1=A@0-3 --owner /dev/nvme2n1=B@4,6 --dir /d --load-at-us 7 -- m x --dir";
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
    let whole = read("--owner /dev/a=A@0-1 --dir /d -- m", &[LIMIT]).expect("a call");
    assert_eq!(
        whole.words,
        ["load", "steady", "saturation", "restart", "refill"]
    );
    let padded = [("KESTRIKE_CELL_LIMIT_S", "090")];
    let last = read("--owner /dev/a=A@126-127 --dir /d -- m", &padded).expect("a call");
    assert_eq!(
        (&last.owners[0].cpus[..], last.limit_us),
        (&[126, 127][..], 210_000_000)
    );
}

#[test]
fn a_faulty_call_is_refused_by_its_reason() {
    for (line, reason) in [
        ("--owner /dev/a=A@0-1 --dir /d", "behind -- is missing"),
        ("--owner /dev/a=A@0-1 --dir /d --", "behind -- is missing"),
        ("--dir /d -- m", "--owner is missing"),
        ("--owner /dev/a=@0-1 --dir /d -- m", "--owner takes"),
        (
            "--owner /dev/a=A@0-1 --dir d -- m",
            "--dir takes an absolute",
        ),
        (
            "--owner /dev/a=A@0-1 --dir /a/../d -- m",
            "--dir takes an absolute",
        ),
        ("--owner /dev/a=A@0 --dir /d -- m", "two processors or more"),
        ("--owner /dev/a=A@127-128 --dir /d -- m", "below 128"),
        ("--owner a=A@0-1 --dir /d -- m", "a node under /dev"),
        (
            "--owner /dev/a=A@0-1 --owner /dev/b=B@1-2 --dir /d -- m",
            "A and B share",
        ),
        (
            "--owner /dev/a=A@0-1 --owner /dev/b=A@2-3 --dir /d -- m",
            "A and A share",
        ),
        (
            "--owner /dev/a=A@0-1 --owner /dev/a=B@2-3 --dir /d -- m",
            "A and B share",
        ),
        ("--owner /dev/a=A@0-1 -- m", "--dir is missing"),
        (
            "--owner /dev/a=A@0-1 --dir /d --load-at-us +5 -- m",
            "--load-at-us takes",
        ),
    ] {
        let refused = read(line, &[LIMIT]).err().expect(line);
        assert!(refused.contains(reason), "{line}: {refused}");
    }
    let line = "--owner /dev/a=A@0-1 --dir /d -- m";
    for (environ, reason) in [
        (vec![], "KESTRIKE_CELL_LIMIT_S takes"),
        (
            vec![("KESTRIKE_CELL_LIMIT_S", "+90")],
            "KESTRIKE_CELL_LIMIT_S takes a whole",
        ),
        (
            vec![("KESTRIKE_CELL_LIMIT_S", "0")],
            "KESTRIKE_CELL_LIMIT_S takes 1 to 604800",
        ),
        (
            vec![("KESTRIKE_CELL_LIMIT_S", "604801")],
            "KESTRIKE_CELL_LIMIT_S takes 1 to 604800",
        ),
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
    assert_eq!(share("4097", 2), Ok(2048));
    assert!(share("1", 2).is_err_and(|why| why.contains("1 free")));
    for other in ["", "+8", "0008", "8 8"] {
        assert!(share(other, 2).is_err(), "{other:?}");
    }
    let scratch = Scratch::new("measure-host-start-free");
    let count = scratch.0.join("count");
    fs::write(&count, "4097\n").expect("a count");
    assert_eq!(free(&count).as_deref(), Ok("4097"));
    fs::write(&count, " ".repeat(4097)).expect("a long file");
    assert!(free(&count).is_err() && free(&scratch.0).is_err());
}

#[test]
fn a_clock_is_the_host_s_where_this_process_and_its_children_share_the_first_namespace() {
    let own = PathBuf::from("/proc/self/ns");
    assert!(
        host_clock(&own).expect("the namespaces"),
        "the case runs in the host's time"
    );
    let scratch = Scratch::new("measure-host-start-clock");
    let entry = |name: &str, target: &str| symlink(target, scratch.0.join(name)).expect(name);
    let clock = || host_clock(&scratch.0).map_err(|error| error.kind());
    assert_eq!(clock(), Err(std::io::ErrorKind::NotFound));
    entry("uts", "/proc/self/ns/uts");
    assert_eq!(clock(), Ok(true), "a kernel with no time namespace");
    if own.join("time").exists() {
        entry("time", "/proc/self/ns/time");
        entry("time_for_children", "/proc/self/ns/uts");
        assert_eq!(clock(), Ok(false), "children in another namespace");
    }
}

fn ended(pid: Option<u32>, exit: Option<i32>, signal: Option<i32>, unread: Option<&str>) -> Ended {
    Ended {
        state: "/d/owner".into(),
        pid,
        exit,
        signal,
        unread: unread.map(str::to_owned),
    }
}

#[test]
fn the_record_states_each_owner_s_own_end_and_a_failed_write_leaves_it_to_the_caller() {
    let scratch = Scratch::new("measure-host-start-record");
    let line = "--owner /dev/a=A@0-1 --owner /dev/b=B@2-3 --owner /dev/c=C@4-5 --owner /dev/e=E@6-7 \
                --dir /d --load-at-us 7 -- m";
    let mut asked = read(line, &[LIMIT]).expect("a call");
    (asked.dir, asked.pages) = (scratch.0.clone(), 9);
    let ran = |refusal: Option<&str>| Ran {
        owners: vec![
            ended(Some(11), Some(0), None, None),
            ended(Some(12), None, Some(9), None),
            ended(Some(13), None, None, Some("it still ran")),
            ended(None, None, None, None),
        ],
        released_us: vec![("load", 21)],
        refusal: refusal.map(str::to_owned),
        asks: 2,
    };
    let boot = boot_id(BOOT_ID.as_ref()).expect("this boot");
    let boot = boot.to_str().expect("its text");
    let whole = record(&asked, &ran(Some("a \"quoted\" cause")), boot);
    assert!(crate::json::parse(&whole).is_ok(), "{whole}");
    let kernel = fs::read_to_string(BOOT_ID).expect("the kernel's boot");
    let kernel = format!(r#""boot_id": "{}""#, kernel.trim());
    for text in [
        kernel.as_str(),
        r#""refusal": "a \"quoted\" cause""#,
        r#""device": "/dev/a", "serial": "A", "cpus": [0, 1], "state": "/d/owner", "pid": 11, "exit": 0, "signal": null, "unread": null"#,
        r#""serial": "B", "cpus": [2, 3], "state": "/d/owner", "pid": 12, "exit": null, "signal": 9, "unread": null"#,
        r#""serial": "C", "cpus": [4, 5], "state": "/d/owner", "pid": 13, "exit": null, "signal": null, "unread": "it still ran""#,
        r#""serial": "E", "cpus": [6, 7], "state": "/d/owner", "pid": null, "exit": null, "signal": null, "unread": null"#,
        r#""releases": [{"phase": "load", "released_us": 21}]"#,
        r#""load_at_us": 7, "hugepages": 9"#,
        r#""exit": 1}"#,
    ] {
        assert!(whole.contains(text), "{text}: {whole}");
    }
    assert!(record(&asked, &ran(None), boot).ends_with("\"exit\": 0}\n"));
    assert!(written(&asked, ran(None), boot).is_ok());
    let kept = fs::read_to_string(scratch.0.join("start-record")).expect("the record");
    assert_eq!(kept, record(&asked, &ran(None), boot));
    let taken = written(&asked, ran(Some("late")), boot)
        .err()
        .expect("an entry stands");
    assert_eq!(taken.0, 3);
    assert!(
        taken.1.ends_with(&record(&asked, &ran(Some("late")), boot)),
        "{}",
        taken.1
    );
}

#[test]
fn a_call_that_is_refused_ahead_of_its_owners_exits_2_and_leaves_an_entry_at_dir() {
    let scratch = Scratch::new("measure-host-start-refused");
    let call = |dir: &str| {
        let line = format!("--owner /dev/a=A@0-1 --dir {dir} -- m");
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let environ = vec![(LIMIT.0.into(), LIMIT.1.into())];
        prepared(&args, environ).err().expect(dir)
    };
    let at = |name: &str| scratch.0.join(name).display().to_string();
    fs::write(at("taken"), "kept").expect("an entry");
    assert!(call(&at("taken")).contains("an entry stands"));
    assert_eq!(fs::read(at("taken")).expect("the entry"), b"kept");
    fs::create_dir(at("open")).expect("a directory");
    fs::set_permissions(at("open"), fs::Permissions::from_mode(0o777)).expect("its mode");
    symlink(at("open"), at("link")).expect("a link");
    for above in ["open", "link"] {
        let refused = call(&at(&format!("{above}/run")));
        assert!(refused.contains("another user can write"), "{refused}");
        assert!(refused.contains("/open\""), "{refused}");
    }
    assert!(!scratch.0.join("open/run").exists());
    assert_eq!(run(&["--dir".into(), at("run").into()]), 2);
}

#[test]
fn a_variable_that_an_owner_gets_from_the_command_is_refused_in_its_environment() {
    let named = ["DEVICE", "ADMITTED_SERIAL", "STATE", "STEP", "HUGEPAGES"];
    let named = named.map(|name| format!("KESTRIKE_CELL_{name}"));
    assert_eq!(OWN.map(str::to_owned), named);
    for name in &named {
        let refused = read("--owner /dev/a=A@0-1 --dir /d -- m", &[LIMIT, (name, "x")]);
        let refused = refused.err().expect(name);
        assert!(refused.starts_with(&format!("{name} is set")), "{refused}");
    }
}
