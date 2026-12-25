use crate::scratch::{cured, named, own_dir};

#[test]
fn a_scratch_directory_s_name_has_one_length_for_every_process_id() {
    assert_eq!(named("cell", 7, 0xabc), "cell-0000007-0000000000000abc");
    let lengths = [1, 99_999, 100_000, 4_194_304].map(|pid| named("cell", pid, u64::MAX).len());
    assert_eq!(lengths, [29; 4], "a process ID up to Linux's limit of 2^22");
    let made = own_dir(&std::env::temp_dir(), "cell", 0o700);
    let name = made.file_name().unwrap().to_str().unwrap().to_owned();
    std::fs::remove_dir(&made).unwrap();
    assert_eq!(name.len(), 29, "{name}");
    let pid = format!("cell-{:07}-", std::process::id());
    assert!(name.starts_with(&pid), "{name}");
}

/// The panic of a refused base ends in what its reader does next, and a refused owner's, which
/// no `HOME` cures, reads as the selection wrote it.
#[test]
fn a_refused_base_s_text_names_the_home_to_run_the_tests_with_and_a_refused_owner_s_names_none() {
    let base = "scratch base /tmp refused at /tmp; fallback /home/u/.tmp/kestrike-scratch refused at /home";
    assert_eq!(
        cured(base.to_owned()),
        format!(
            "{base}; run the tests with a HOME whose every directory from / down is root's or \
             this user's, closed to writes by group and others, on a local file system, and name \
             Cargo's and rustup's present homes in CARGO_HOME and RUSTUP_HOME"
        )
    );
    let absent = "scratch base /tmp refused at /tmp; HOME names no absolute fallback";
    assert!(cured(absent.to_owned()).starts_with(&format!("{absent}; run the tests with a HOME ")));
    let owner = "scratch owner 0 is refused: /proc/sys/kernel/overflowuid reads Some(\"0\\n\")";
    assert_eq!(cured(owner.to_owned()), owner);
}
