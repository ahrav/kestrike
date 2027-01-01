use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use super::super::owners::{Ended, OWN, Ran};
use super::{arguments, free, host_clock, host_pids, prepared, record, run, share, written};
use crate::hardware_host::{BOOT_ID, boot_id};
use crate::paths::tests::Scratch;

fn read(line: &str, environ: &[(&str, &str)]) -> Result<super::Asked, String> {
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    let environ = environ.iter();
    let environ = environ.map(|(name, value)| (name.into(), value.into()));
    arguments(&args, environ.collect())
}

const LIMIT: (&str, &str) = ("KESTRIKE_CELL_LIMIT_S", "90");
const COMPOSED_INPUT: &str = include_str!(
    "../../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/input.rs"
);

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
    let whole = read("--owner /dev/nvme0n1=A@0-1 --dir /d -- m", &[LIMIT]).expect("a call");
    assert_eq!(
        whole.words,
        ["load", "steady", "saturation", "restart", "refill"]
    );
    let padded = [("KESTRIKE_CELL_LIMIT_S", "090")];
    let last = read("--owner /dev/nvme0n1=A@126-127 --dir /d -- m", &padded).expect("a call");
    assert_eq!(
        (&last.owners[0].cpus[..], last.limit_us),
        (&[126, 127][..], 210_000_000)
    );
}

#[test]
fn a_faulty_call_is_refused_by_its_reason() {
    for (line, reason) in [
        (
            "--owner /dev/nvme0n1=A@0-1 --dir /d",
            "behind -- is missing",
        ),
        (
            "--owner /dev/nvme0n1=A@0-1 --dir /d --",
            "behind -- is missing",
        ),
        ("--dir /d -- m", "--owner is missing"),
        ("--owner /dev/nvme0n1=@0-1 --dir /d -- m", "--owner takes"),
        (
            "--owner /dev/nvme0n1=A@0-1 --dir d -- m",
            "--dir takes an absolute",
        ),
        (
            "--owner /dev/nvme0n1=A@0-1 --dir /a/../d -- m",
            "--dir takes an absolute",
        ),
        (
            "--owner /dev/nvme0n1=A@0 --dir /d -- m",
            "two processors or more",
        ),
        ("--owner /dev/nvme0n1=A@127-128 --dir /d -- m", "below 128"),
        (
            "--owner /dev/nvme0n1=A@0-1 --owner /dev/nvme1n1=B@1-2 --dir /d -- m",
            "A and B share",
        ),
        (
            "--owner /dev/nvme0n1=A@0-1 --owner /dev/nvme1n1=A@2-3 --dir /d -- m",
            "A and A share",
        ),
        (
            "--owner /dev/nvme0n1=A@0-1 --owner /dev/nvme0n1=B@2-3 --dir /d -- m",
            "A and B share",
        ),
        ("--owner /dev/nvme0n1=A@0-1 -- m", "--dir is missing"),
        (
            "--owner /dev/nvme0n1=A@0-1 --dir /d --load-at-us +5 -- m",
            "--load-at-us takes",
        ),
    ] {
        let refused = read(line, &[LIMIT]).err().expect(line);
        assert!(refused.contains(reason), "{line}: {refused}");
    }
    let line = "--owner /dev/nvme0n1=A@0-1 --dir /d -- m";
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
fn a_phase_of_fills_puts_its_words_behind_load_and_a_value_that_names_none_is_refused_ahead_of_a_start()
 {
    let line = "--owner /dev/nvme0n1=A@0-1 --dir /d -- m";
    let short = ("KESTRIKE_CELL_ENDS", "saturation");
    let filled = ["load", "fills-load", "fills-back", "steady", "saturation"];
    for (fills, words) in [
        ("load", &filled[..]),
        ("load,reads", &filled[..]),
        ("reads", &["load", "steady", "saturation"][..]),
    ] {
        let asked = read(line, &[LIMIT, short, ("KESTRIKE_CELL_FILLS", fills)]).expect(fills);
        assert_eq!(asked.words, words, "{fills}");
    }
    let whole = read(line, &[LIMIT, ("KESTRIKE_CELL_FILLS", "load")]).expect("a call");
    let five = [&filled[..], &["restart", "refill"]].concat();
    assert_eq!(whole.words, five);
    let scratch = Scratch::secluded("measure-host-start-fills");
    let dir = scratch.0.join("run");
    let line = format!("--owner /dev/nvme0n1=A@0-1 --dir {} -- m", dir.display());
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    for fills in [
        "",
        "back",
        "reads,load",
        "load, reads",
        "fills-load",
        "Load",
    ] {
        let environ = [LIMIT, short, ("KESTRIKE_CELL_FILLS", fills)];
        let environ = environ.map(|(name, value)| (name.into(), value.into()));
        let refused = prepared(&args, environ.into()).err().expect(fills);
        let reason =
            format!("KESTRIKE_CELL_FILLS reads {fills:?} and takes load, reads or load,reads");
        assert!(refused.starts_with(&reason), "{fills}: {refused}");
        assert!(!dir.exists(), "{fills}: no owner's directory is made");
    }
    let odd = OsString::from_vec(b"load\xff".to_vec());
    let environ = vec![
        (LIMIT.0.into(), LIMIT.1.into()),
        ("KESTRIKE_CELL_FILLS".into(), odd),
    ];
    let refused = prepared(&args, environ).err().expect("a value of no UTF-8");
    assert!(
        refused.starts_with("KESTRIKE_CELL_FILLS reads"),
        "{refused}"
    );
    let rule = "    pub(super) const RULE: &'static str = \"load, reads or load,reads\";";
    let held = COMPOSED_INPUT.lines().filter(|line| *line == rule).count();
    assert_eq!(held, 1, "the composed measure takes the same three values");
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
    entry("mnt", "/proc/self/ns/mnt");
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
    let line = "--owner /dev/nvme0n1=A@0-1 --owner /dev/nvme1n1=B@2-3 --owner /dev/nvme2n1=C@4-5 --owner /dev/nvme3n1=E@6-7 \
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
        r#""device": "/dev/nvme0n1", "serial": "A", "cpus": [0, 1], "state": "/d/owner", "pid": 11, "exit": 0, "signal": null, "unread": null"#,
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
    assert!(written(&asked, &ran(None), boot).is_ok());
    let kept = fs::read_to_string(scratch.0.join("start-record")).expect("the record");
    assert_eq!(kept, record(&asked, &ran(None), boot));
    let taken = written(&asked, &ran(Some("late")), boot).expect_err("an entry stands");
    assert_eq!(taken.0, 3);
    assert!(
        taken.1.ends_with(&record(&asked, &ran(Some("late")), boot)),
        "{}",
        taken.1
    );
}

#[test]
fn a_call_that_is_refused_ahead_of_its_owners_exits_2_and_leaves_an_entry_at_dir() {
    let scratch = Scratch::secluded("measure-host-start-refused");
    let call = |dir: &str| {
        let line = format!("--owner /dev/nvme0n1=A@0-1 --dir {dir} -- m");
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
    let odd = scratch.0.join(OsString::from_vec(b"odd-\xff".to_vec()));
    fs::create_dir(&odd).expect("a directory of no UTF-8 name");
    symlink(&odd, at("plain")).expect("a link of a UTF-8 name");
    let refused = call(&at("plain/run"));
    assert!(refused.contains("which is not UTF-8"), "{refused}");
    assert_eq!(run(&["--dir".into(), at("run").into()]), 2);
}

#[test]
fn a_variable_that_an_owner_gets_from_the_command_is_refused_in_its_environment() {
    let named = ["DEVICE", "ADMITTED_SERIAL", "STATE", "STEP", "HUGEPAGES"];
    let named = named.map(|name| format!("KESTRIKE_CELL_{name}"));
    assert_eq!(OWN.map(str::to_owned), named);
    let line = "--owner /dev/nvme0n1=A@0-1 --dir /d -- m";
    let local = ["VOLUME", "SERIAL"].map(|name| format!("KESTRIKE_CELL_{name}"));
    for name in named.iter().chain(&local) {
        let refused = read(line, &[LIMIT, (name, "x")]);
        let refused = refused.err().expect(name);
        assert!(refused.starts_with(&format!("{name} is set")), "{refused}");
    }
    for kind in ["nvme", "hdd"] {
        read(line, &[LIMIT, ("KESTRIKE_CELL_KIND", kind)]).expect(kind);
    }
    let refused = read(line, &[LIMIT, ("KESTRIKE_CELL_KIND", "ebs")]);
    let refused = refused.err().expect("a kind that has no local drive");
    let reason = "KESTRIKE_CELL_KIND reads \"ebs\" and takes nvme or hdd";
    assert_eq!(refused, reason);
}

#[test]
fn an_owner_s_device_is_the_plain_node_of_a_whole_nvme_namespace_and_no_other_name() {
    for device in [
        "/dev/sda1",
        "/dev/sdap",
        "/dev/disk/by-id/nvme-made_A",
        "/dev/../dev/nvme0n1",
        "/dev/nvme0n1p1",
        "/dev/nvme0n1/",
        "/dev/nvme0",
        "/dev/nvme0n",
        "/dev/nvmen1",
        "/dev/nvme0c0n1",
        "/dev/nvme0n1 ",
        "nvme0n1",
        "dev/nvme0n1",
    ] {
        let args = [
            "--owner",
            &format!("{device}=A@0-1"),
            "--dir",
            "/d",
            "--",
            "m",
        ];
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let environ = vec![(LIMIT.0.into(), LIMIT.1.into())];
        let refused = arguments(&args, environ).err().expect(device);
        let named = format!(
            "/dev/nvme0n1 and two processors or more below 128, and not Some(\"{device}=A@0-1\")"
        );
        assert!(refused.starts_with("--owner takes"), "{refused}");
        assert!(refused.contains(&named), "{device}: {refused}");
    }
    for device in ["/dev/nvme0n1", "/dev/nvme12n34"] {
        let line = format!("--owner {device}=A@0-1 --dir /d -- m");
        let asked = read(&line, &[LIMIT]).expect(device);
        assert_eq!(asked.owners[0].device, device);
    }
}

#[test]
fn a_serial_is_1_to_20_printable_characters_that_each_reader_of_the_call_splits_alike() {
    let call = |serial: &str| {
        let owner = format!("/dev/nvme0n1={serial}@0-1");
        let args = ["--owner", &owner, "--dir", "/d", "--", "m"];
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        arguments(&args, vec![(LIMIT.0.into(), LIMIT.1.into())])
    };
    for serial in [
        "",
        "A=B",
        "A@B",
        "A B",
        "A\tB",
        "\u{e9}",
        "ABCDEFGHIJKLMNOPQRSTU",
    ] {
        let refused = call(serial).err().expect(serial);
        assert!(refused.contains("1 to 20 printable ASCII"), "{refused}");
    }
    for serial in ["A", "vol0123456789abcdef0", "S/N:_-.+~"] {
        let asked = call(serial).expect(serial);
        assert_eq!(asked.owners[0].serial, serial);
    }
}

#[test]
fn a_process_table_is_the_host_s_in_the_first_pid_namespace_alone() {
    let own = PathBuf::from("/proc/self/ns");
    assert!(
        host_pids(&own).expect("the namespaces"),
        "the case runs in the host's PID namespace"
    );
    let scratch = Scratch::new("measure-host-start-pids");
    let pids = || host_pids(&scratch.0).map_err(|error| error.kind());
    assert_eq!(pids(), Err(std::io::ErrorKind::NotFound));
    symlink("/proc/self/ns/uts", scratch.0.join("pid")).expect("another namespace");
    assert_eq!(pids(), Ok(false));
}

const ELSEWHERE: &str = "KESTRIKE_START_CASE_NAMESPACE";

#[test]
fn a_call_in_another_pid_or_time_namespace_than_the_host_s_is_refused_ahead_of_its_directory() {
    const NAME: &str =
        "a_call_in_another_pid_or_time_namespace_than_the_host_s_is_refused_ahead_of_its_directory";
    let namespaces = [
        (
            "pid",
            "-Urpf --kill-child",
            "the PID namespace of this command is not the host's",
        ),
        (
            "time",
            "-UrT",
            "a time namespace of this command is not the host's",
        ),
    ];
    if let Some(inside) = std::env::var_os(ELSEWHERE) {
        let own = namespaces.into_iter().find(|(word, ..)| inside == *word);
        let (_, _, reason) = own.expect("a namespace of the case");
        let scratch = Scratch::new("measure-host-start-elsewhere");
        let dir = scratch.0.join("run");
        let line = format!("--owner /dev/nvme0n1=A@0-1 --dir {} -- m", dir.display());
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let environ = vec![(LIMIT.0.into(), LIMIT.1.into())];
        let refused = prepared(&args, environ).err().expect(reason);
        assert!(refused.contains(reason), "{refused}");
        assert!(!dir.exists());
        return;
    }
    for (word, flags, _) in namespaces {
        let unshared = || {
            let mut command = Command::new("unshare");
            command.args(flags.split(' ')).arg("--");
            command
        };
        let mut probe = unshared();
        probe.arg("true");
        let probe = crate::restart::bounded(probe, Duration::from_secs(30));
        if !probe.status.success() {
            eprintln!(
                "skipped: {NAME}: the host gave no {word} namespace: {}",
                String::from_utf8_lossy(&probe.stderr).trim()
            );
            continue;
        }
        let test = crate::restart::case_id(module_path!(), NAME);
        let mut run = unshared();
        run.arg(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", &test, "--nocapture"])
            .env(ELSEWHERE, word);
        let run = crate::restart::bounded(run, Duration::from_secs(120));
        let output = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && output.contains("1 passed"),
            "{word}: {output}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
