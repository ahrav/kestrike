//! Only a process that claims the wrapper's token uses descriptor 3 as its saved stdout.

use super::PLACE;
use crate::restart::{role_needs_its_token, started_by_shell};
use std::{
    env,
    ffi::OsString,
    fs,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    process,
};

fn arguments(role: &str) -> Option<(PathBuf, Vec<OsString>)> {
    let place = started_by_shell(PLACE)?;
    let bytes =
        fs::read(place.join(format!("{role}.args"))).expect("wrapper supplied argument bytes");
    let args = bytes
        .split_inclusive(|&b| b == 0)
        .map(|arg| OsString::from_vec(arg.strip_suffix(&[0]).unwrap().to_vec()))
        .collect();
    // SAFETY: dup2 and close take descriptor numbers by value. Descriptor 3 belongs to the wrapper's process.
    unsafe {
        assert_eq!(libc::dup2(3, 1), 1);
        assert_eq!(libc::close(3), 0);
    }
    Some((place, args))
}

#[test]
fn runner() {
    let Some((place, words)) = arguments("runner") else {
        return;
    };
    if env::var_os("SNAPSHOT").is_some() {
        let vars: Vec<_> = env::vars_os()
            .map(|(k, v)| [k.as_bytes(), b"=", v.as_bytes(), b"\0"].concat())
            .collect();
        fs::write(place.join("variables"), vars.concat()).unwrap();
    }
    if env::var_os("KEEP_DISPOSITION").is_none() {
        kestrike_tools::stream::catch_file_size_signal().unwrap();
    }
    process::exit(i32::from(kestrike_tools::peak_rss::entry(&words)));
}

#[test]
fn memory() {
    let Some((place, args)) = arguments("memory") else {
        return;
    };
    let resident = vec![1u8; 64 << 20];
    std::hint::black_box(&resident);
    let end = match args.as_slice() {
        [] => 0,
        [arg] if arg == "--test-threads=4" => {
            println!("['--test-threads=4']");
            3
        }
        [arg] if arg == "length" => {
            println!("{}", resident.len());
            0
        }
        [arg] if arg == "wait" => {
            fs::write(place.join("ready"), b"ready").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(45));
            4
        }
        _ => panic!("unexpected memory role arguments: {args:?}"),
    };
    std::hint::black_box(resident);
    process::exit(end);
}

#[test]
fn only_a_claimed_wrapper_start_reads_its_arguments() {
    for role in ["runner", "memory"] {
        role_needs_its_token(
            &format!("peak_rss::roles::{role}"),
            &[PLACE],
            PLACE,
            "wrapper supplied argument bytes",
        );
    }
}
