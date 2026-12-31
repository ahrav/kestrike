use super::program::{LockStep, ProgramUnlocked, lock, ranges};
use super::{LinuxPlatform, OsCode, Platform};

/// The two files with inode 1234 exercise device matching: `ranges` selects only the mappings on 103:01.
const LIST: &str = "\
aaaac0000000-aaaac0a10000 r-xp 00000000 103:01 1234                      /usr/local/bin/kestrike-owner
aaaac0a1f000-aaaac0a80000 r--p 00a0f000 103:01 1234                      /usr/local/bin/kestrike-owner
aaaac0a80000-aaaac0a90000 rw-p 00a70000 103:01 1234                      /usr/local/bin/kestrike-owner
aaaac0a90000-aaaac0b00000 rw-p 00000000 00:00 0 
aaaae0000000-aaaae0021000 rw-p 00000000 00:00 0                          [heap]
ffff80000000-ffffa0000000 rw-s 00000000 00:0f 77                         /dev/hugepages/rtemap_0
ffffa0000000-ffffa0800000 ---p 00000000 00:00 0 
ffffa0800000-ffffa0900000 r--p 00000000 fd:00 1234                       /data/another device
ffffa1000000-ffffa1190000 r-xp 00000000 103:01 9001                      /usr/lib64/libc.so.6
ffffa1190000-ffffa11a0000 ---p 00190000 103:01 9001                      /usr/lib64/libc.so.6
ffffa11a0000-ffffa11a4000 r--p 00190000 103:01 9001                      /usr/lib64/libc.so.6
ffffa11a4000-ffffa11a6000 rw-p 00194000 103:01 9001                      /usr/lib64/libc.so.6
ffffa2000000-ffffa2010000 r--s 00000000 103:01 4242                      /var/lib/a data file (deleted)
ffffa3000000-ffffa3001000 r-xp 00000000 00:00 0                          [vdso]
fffff0000000-fffff0021000 rw-p 00000000 00:00 0                          [stack]
";

#[test]
fn the_ranges_are_the_readable_mappings_of_each_file_mapped_executable() {
    assert_eq!(
        ranges(LIST.as_bytes()),
        Some(vec![
            (0xaaaa_c000_0000, 0xaaaa_c0a1_0000),
            (0xaaaa_c0a1_f000, 0xaaaa_c0a8_0000),
            (0xaaaa_c0a8_0000, 0xaaaa_c0a9_0000),
            (0xffff_a100_0000, 0xffff_a119_0000),
            (0xffff_a11a_0000, 0xffff_a11a_4000),
            (0xffff_a11a_4000, 0xffff_a11a_6000),
        ])
    );
}

#[test]
fn a_list_outside_the_kernel_s_form_yields_no_ranges() {
    let whole = "1000-2000 r-xp 00000000 fd:00 7 /bin/a\n";
    assert_eq!(ranges(whole.as_bytes()), Some(vec![(0x1000, 0x2000)]));
    for list in [
        "",
        "1000-2000 r-xp 00000000 fd:00 7 /bin/a",
        "1000-2000 r-xp 00000000 fd:00 7 /bin/a\n3000-4000 r--p 0000",
        "1000-2000 r-xp 00000000 fd:00 7 /bin/a\n\n",
        "2000-2000 r-xp 00000000 fd:00 7 /bin/a\n",
        "2000-1000 r-xp 00000000 fd:00 7 /bin/a\n",
        "1000-2000 r-x 00000000 fd:00 7 /bin/a\n",
        "1000-2000 rwxpp 00000000 fd:00 7 /bin/a\n",
        "1000-2000 xr-p 00000000 fd:00 7 /bin/a\n",
        "1000-2000 r-xz 00000000 fd:00 7 /bin/a\n",
        "1000-2000 r-xp 00000000 fd00 7 /bin/a\n",
        "1000-2000 r-xp 00000000 fd:00 0x7 /bin/a\n",
        "1000-2000 r-xp 00000000 fd:00\n",
        "1000-2000 r-xp fd:00 7 /bin/a\n",
        "1000 r-xp 00000000 fd:00 7 /bin/a\n",
        "1000-2000  r-xp 00000000 fd:00 7 /bin/a\n",
        "1000-2A00 r-xp 00000000 fd:00 7 /bin/a\n",
        "+1000-2000 r-xp 00000000 fd:00 7 /bin/a\n",
        "1000-20000000000000000 r-xp 00000000 fd:00 7 /bin/a\n",
    ] {
        assert_eq!(ranges(list.as_bytes()), None, "{list:?}");
    }
}

fn refusal(step: LockStep, code: i32, locked: u64, unlocked: Option<u64>) -> ProgramUnlocked {
    ProgramUnlocked {
        step,
        code: OsCode(code),
        locked,
        unlocked,
        limit: Some((65_536, u64::MAX)),
    }
}

#[test]
fn a_lock_takes_each_range_in_order_and_stops_at_the_first_one_refused() {
    let list = "\
1000-3000 r-xp 00000000 fd:00 7 /bin/a
5000-6000 r--p 00002000 fd:00 7 /bin/a
8000-c000 rw-p 00003000 fd:00 7 /bin/a
";
    let limit = || Some((65_536, u64::MAX));
    let mut calls = Vec::new();
    let locked = lock(
        Ok(list.into()),
        |start, len| {
            calls.push((start, len));
            Ok(())
        },
        limit,
    );
    assert_eq!(locked, Ok(0x2000 + 0x1000 + 0x4000));
    assert_eq!(
        calls,
        [(0x1000, 0x2000), (0x5000, 0x1000), (0x8000, 0x4000)]
    );

    let mut calls = Vec::new();
    let locked = lock(
        Ok(list.into()),
        |start, len| {
            calls.push((start, len));
            match start {
                0x5000 => Err(OsCode(libc::ENOMEM)),
                _ => Ok(()),
            }
        },
        limit,
    );
    let unlocked = Some(0x1000 + 0x4000);
    assert_eq!(
        locked,
        Err(refusal(LockStep::Lock, libc::ENOMEM, 0x2000, unlocked))
    );
    assert_eq!(calls, [(0x1000, 0x2000), (0x5000, 0x1000)]);
}

#[test]
fn a_list_that_failed_to_read_or_holds_another_form_locks_no_range() {
    let limit = || Some((65_536, u64::MAX));
    let mut calls = 0;
    let mut counted = |_, _| {
        calls += 1;
        Ok(())
    };
    let unread = lock(Err(OsCode(libc::EACCES)), &mut counted, limit);
    assert_eq!(unread, Err(refusal(LockStep::Maps, libc::EACCES, 0, None)));
    let cut = "1000-3000 r-xp 00000000 fd:00 7 /bin/a\n5000-6000 r--p 0000";
    let malformed = lock(Ok(cut.into()), &mut counted, limit);
    assert_eq!(
        malformed,
        Err(refusal(LockStep::Maps, libc::EINVAL, 0, None))
    );
    assert_eq!(calls, 0);
}

#[test]
fn a_refusal_prints_its_step_its_bytes_and_the_limits_read() {
    let refused = ProgramUnlocked {
        limit: Some((0, u64::MAX)),
        ..refusal(LockStep::Lock, 12, 8192, Some(4096))
    };
    assert_eq!(
        refused.to_string(),
        "step=lock errno=12 locked=8192 unlocked=4096 memlock_soft=0 memlock_hard=unlimited"
    );
    let unread = ProgramUnlocked {
        limit: None,
        ..refusal(LockStep::Maps, 22, 0, None)
    };
    assert_eq!(
        unread.to_string(),
        "step=maps errno=22 locked=0 unlocked=unread memlock_soft=unread memlock_hard=unread"
    );
}

fn status_kb(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(name)).unwrap();
    let value = line[name.len()..].trim().strip_suffix(" kB").unwrap();
    value.trim().parse().unwrap()
}

/// The kernel marks locked mappings with `lo` on their `VmFlags` lines in `/proc/self/smaps`.
fn locked_at(address: usize) -> bool {
    let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
    let mut inside = false;
    for line in smaps.lines() {
        let range = line
            .split(' ')
            .next()
            .and_then(|range| range.split_once('-'));
        let bounds = range.and_then(|(start, end)| {
            let start = usize::from_str_radix(start, 16).ok()?;
            Some((start, usize::from_str_radix(end, 16).ok()?))
        });
        if let Some((start, end)) = bounds {
            inside = start <= address && address < end;
        } else if inside && let Some(flags) = line.strip_prefix("VmFlags:") {
            return flags.split(' ').any(|flag| flag == "lo");
        }
    }
    panic!("no mapping holds {address:#x}");
}

fn limit() -> (u64, u64) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` record, which `limit` holds.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &raw mut limit) },
        0
    );
    (limit.rlim_cur, limit.rlim_max)
}

/// A successful lock counts toward `VmLck` and sets `lo` in `VmFlags` for the mapping containing this function.
/// If locking fails, the error reports the `RLIMIT_MEMLOCK` limit that `getrlimit` returned.
#[test]
fn the_linux_platform_locks_this_program_or_names_the_limit_it_read() {
    let here = the_linux_platform_locks_this_program_or_names_the_limit_it_read as fn() as usize;
    match LinuxPlatform.lock_program() {
        Ok(bytes) => {
            assert!(bytes > 0);
            if cfg!(any(kestrike_asan, kestrike_tsan)) {
                assert!(
                    !locked_at(here),
                    "premise: the sanitizer's runtime answers `mlock` with 0 and locks nothing"
                );
                return;
            }
            assert!(status_kb("VmLck:") * 1024 >= bytes, "{bytes}");
            assert!(locked_at(here));
        }
        Err(unlocked) => {
            let (soft, hard) = limit();
            assert_eq!(unlocked.step, LockStep::Lock, "{unlocked}");
            assert_eq!(unlocked.limit, Some((soft, hard)));
            let total = unlocked.locked + unlocked.unlocked.unwrap();
            assert!(soft < total, "{unlocked}");
            let code = match soft {
                0 => libc::EPERM,
                _ => libc::ENOMEM,
            };
            assert_eq!(unlocked.code, OsCode(code), "{unlocked}");
        }
    }
}
