use std::cell::Cell;
use std::io;
use std::time::{Duration, Instant};

use super::lease::granted_by;

const FAR: Duration = Duration::from_secs(60);
const NEAR: Duration = Duration::from_millis(50);

fn refusal(errno: libc::c_int) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(errno))
}

#[test]
fn a_lease_request_repeats_past_eagain_and_ends_at_einval_another_error_or_its_bound() {
    let asked = Cell::new(0_u32);
    let asked = &asked;
    let script = |answers: &'static [libc::c_int]| {
        asked.set(0);
        move || {
            let turn = asked.replace(asked.get() + 1) as usize;
            match answers.get(turn).or(answers.last()) {
                Some(0) | None => Ok(()),
                Some(errno) => refusal(*errno),
            }
        }
    };
    let local = || Ok(false);
    let networked = || Ok(true);
    let unread = || Err(io::Error::from_raw_os_error(libc::EIO));

    let granted = granted_by(script(&[libc::EAGAIN, libc::EAGAIN, 0]), local, FAR);
    assert_eq!(
        (granted.ok(), asked.get()),
        (Some(true), 3),
        "two refusals with EAGAIN, then the grant"
    );
    let granted = granted_by(script(&[libc::EINVAL]), local, FAR);
    assert_eq!(
        (granted.ok(), asked.get()),
        (Some(false), 1),
        "EINVAL is the file system's answer"
    );
    let granted = granted_by(script(&[libc::EACCES]), networked, FAR);
    let code = granted.map_err(|refused| refused.raw_os_error());
    assert_eq!(
        (code, asked.get()),
        (Err(Some(libc::EACCES)), 1),
        "another error ends the request at once"
    );
    let began = Instant::now();
    let granted = granted_by(script(&[libc::EAGAIN]), local, NEAR);
    let code = granted.map_err(|refused| refused.raw_os_error());
    assert_eq!(
        code,
        Err(Some(libc::EAGAIN)),
        "EAGAIN past the bound on a local file system is an error"
    );
    assert!(began.elapsed() >= NEAR, "{:?}", began.elapsed());
    let granted = granted_by(script(&[libc::EAGAIN, libc::EAGAIN, 0]), networked, FAR);
    assert_eq!(
        (granted.ok(), asked.get()),
        (Some(true), 3),
        "two refusals with EAGAIN on NFS or SMB, then the grant"
    );
    let began = Instant::now();
    let granted = granted_by(script(&[libc::EAGAIN]), networked, NEAR);
    assert_eq!(
        granted.ok(),
        Some(false),
        "EAGAIN past the bound on NFS or SMB reads as no lease"
    );
    assert!(began.elapsed() >= NEAR, "{:?}", began.elapsed());
    let granted = granted_by(script(&[libc::EAGAIN]), unread, Duration::ZERO);
    let code = granted.map_err(|refused| refused.raw_os_error());
    assert_eq!(
        (code, asked.get()),
        (Err(Some(libc::EIO)), 1),
        "a failed read of the file system's type is the request's error"
    );
}

#[test]
fn the_cell_s_lease_request_is_this_module_s_text_behind_its_opening_comment() {
    let own = include_str!("lease.rs");
    let cell =
        include_str!("storage/device/spdk/hardware_tests/cell/commands_tests/lease_tests.rs");
    let (opening, body) = own.split_once("\n\n").unwrap();
    assert!(
        opening.lines().all(|line| line.starts_with("//!")),
        "{opening}"
    );
    assert_eq!(body, cell, "the two copies of the lease request differ");
}
