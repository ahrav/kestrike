//! The direct exec control exposes the original environment entries in their original order.

use super::*;
use crate::{
    exec_support,
    restart::{expect_child, started_again},
};
use std::ffi::{OsStr, OsString};

const RAW: &str = "PEAK_CASE_RAW";

#[test]
fn raw_runner() {
    if started_again(RAW).is_some() {
        kestrike_tools::stream::catch_file_size_signal().unwrap();
        let words = ["run", "/usr/bin/env", "-0"].map(OsString::from);
        std::process::exit(i32::from(kestrike_tools::peak_rss::entry(&words)));
    }
}

#[test]
fn the_exec_image_drops_a_nameless_entry_and_orders_the_remaining_names() {
    let dir = files();
    let env = [
        ("Z".into(), "last".into()),
        ("".into(), "NAMELESS".into()),
        ("PEAK_RSS_RECORD".into(), "peak-rss.txt".into()),
        (RAW.into(), dir.0.as_os_str().into()),
        ("A".into(), "first".into()),
        ("A".into(), "second".into()),
    ];
    let control = run(exec_support::raw(
        Path::new("/usr/bin/env"),
        &[OsStr::new("-0")],
        &env,
        &dir.0,
    ));
    let before: Vec<u8> = env
        .iter()
        .flat_map(|(k, v)| [k.as_bytes(), b"=", v.as_bytes(), b"\0"].concat())
        .collect();
    outcome(&control, 0, &before);
    expect_child(&dir.0);
    let args = [
        "--exact",
        "peak_rss::raw::raw_runner",
        "--nocapture",
        "--test-threads=2",
    ]
    .map(OsStr::new);
    let out = run(exec_support::raw(
        &env::current_exe().unwrap(),
        &args,
        &env,
        &dir.0,
    ));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stderr, b"");
    let prefix = b"\nrunning 1 test\n";
    let after = out.stdout.strip_prefix(prefix).unwrap();
    let head = [
        b"A=first\0PEAK_CASE_RAW=".as_slice(),
        dir.0.as_os_str().as_bytes(),
        b"\0PEAK_RSS_OWN=/tmp/peak-rss-own-",
    ]
    .concat();
    let own = after.strip_prefix(head.as_slice()).unwrap();
    let tail = str::from_utf8(&own[8..]).unwrap();
    let runner = tail
        .strip_prefix("/own\0PEAK_RSS_RUNNER=")
        .and_then(|rest| rest.strip_suffix("\0Z=last\0"))
        .unwrap();
    assert!(runner.parse::<u32>().is_ok_and(|id| id > 1), "{runner}");
}
